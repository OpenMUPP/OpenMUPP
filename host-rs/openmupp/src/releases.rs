// SPDX-License-Identifier: GPL-3.0-or-later
//! The firmware of the GitHub Releases for "mupp update latest" (docs/firmware-update.md, "Update from the releases").
//! Port of `host/src/openmupp/releases.py`.
//!
//! [`release`] reads the latest release, or the release of one tag, from the GitHub API. [`manifest`] reads its
//! manifest.json (docs/development.md, "Release"). [`select`] finds the image for the board, the image type and the
//! personalities of the probe. [`download`] puts the image in the cache directory and checks its size and its SHA-256.
//!
//! The functions get the HTTP access through the [`Fetch`] trait. [`GitHub`] uses HTTPS with the TLS library of the
//! operating system (native-tls), [`fake::FakeGitHub`] is a fake API for the tests.
//!
//! The environment variable GITHUB_TOKEN gives access to a draft release, for the test of a release before a person
//! publishes it.

#[cfg(any(test, feature = "fake"))]
pub mod fake;

use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const REPOSITORY: &str = "OpenMUPP/OpenMUPP";
pub const API: &str = "https://api.github.com/repos/OpenMUPP/OpenMUPP";
pub const RELEASES_PAGE: &str = "https://github.com/OpenMUPP/OpenMUPP/releases";
pub const MANIFEST: &str = "manifest.json";
pub const MANIFEST_FORMAT: u64 = 1;
pub const JSON_ACCEPT: &str = "application/vnd.github+json";
pub const ASSET_ACCEPT: &str = "application/octet-stream";
/// The timeout of the connection and of each read and write, as the socket timeout of Python.
pub const TIMEOUT: Duration = Duration::from_secs(30);

/// No release, no manifest or no image for the probe, or a bad download.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseError(pub String);

impl fmt::Display for ReleaseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ReleaseError {}

/// The HTTP access to the GitHub API.
pub trait Fetch {
    /// The body of a GET request with this Accept header.
    fn fetch(&self, url: &str, accept: &str) -> Result<Vec<u8>, ReleaseError>;
}

/// The GitHub API over HTTPS.
pub struct GitHub {
    agent: ureq::Agent,
    token: Option<String>,
}

impl GitHub {
    /// The API with the token from GITHUB_TOKEN, if set.
    pub fn new() -> GitHub {
        GitHub::with_token(std::env::var("GITHUB_TOKEN").ok())
    }

    /// The API with this token. An empty token is no token.
    pub fn with_token(token: Option<String>) -> GitHub {
        use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
        let tls = TlsConfig::builder()
            .provider(TlsProvider::NativeTls)
            // The certificates of the operating system, not a bundled list
            .root_certs(RootCerts::PlatformVerifier)
            .build();
        let agent = ureq::Agent::config_builder()
            .tls_config(tls)
            .user_agent("openmupp")
            // GitHub sends an asset from another host, which refuses the token
            .redirect_auth_headers(ureq::config::RedirectAuthHeaders::SameHost)
            .timeout_connect(Some(TIMEOUT))
            .timeout_per_read(Some(TIMEOUT))
            .timeout_per_write(Some(TIMEOUT))
            .build()
            .into();
        GitHub {
            agent,
            token: token.filter(|token| !token.is_empty()),
        }
    }
}

impl Default for GitHub {
    fn default() -> GitHub {
        GitHub::new()
    }
}

fn connect_error(reason: impl fmt::Display) -> ReleaseError {
    ReleaseError(format!(
        "cannot connect to GitHub ({reason}). Download the image from {RELEASES_PAGE} and use --file"
    ))
}

impl Fetch for GitHub {
    fn fetch(&self, url: &str, accept: &str) -> Result<Vec<u8>, ReleaseError> {
        let mut request = self.agent.get(url).header("Accept", accept);
        if let Some(token) = &self.token {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        match request.call() {
            Ok(mut response) => response
                .body_mut()
                .with_config()
                .limit(64 * 1024 * 1024)
                .read_to_vec()
                .map_err(connect_error),
            Err(ureq::Error::StatusCode(code)) => {
                let reason = ureq::http::StatusCode::from_u16(code)
                    .ok()
                    .and_then(|status| status.canonical_reason())
                    .unwrap_or("");
                Err(ReleaseError(format!(
                    "GitHub refused {url}: HTTP {code} {reason}"
                )))
            }
            Err(error) => Err(connect_error(error)),
        }
    }
}

fn json(data: &[u8], what: &str) -> Result<Value, ReleaseError> {
    serde_json::from_slice(data)
        .map_err(|error| ReleaseError(format!("{what} is not valid JSON: {error}")))
}

/// A JSON value as `%s` of Python shows it: a string without quotes, None for a missing value.
fn text(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => "None".to_owned(),
        Some(Value::String(text)) => text.clone(),
        Some(Value::Bool(true)) => "True".to_owned(),
        Some(Value::Bool(false)) => "False".to_owned(),
        Some(other) => other.to_string(),
    }
}

/// The tag of a release.
pub fn tag(found: &Value) -> String {
    text(found.get("tag_name"))
}

/// The GitHub release (API JSON) with the tag version, or the latest release.
pub fn release(fetch: &dyn Fetch, version: Option<&str>) -> Result<Value, ReleaseError> {
    let Some(version) = version else {
        return json(
            &fetch.fetch(&format!("{API}/releases/latest"), JSON_ACCEPT)?,
            "the latest release",
        );
    };
    // Only the list has the drafts. The first 100 releases are sufficient for many years.
    let list = json(
        &fetch.fetch(&format!("{API}/releases?per_page=100"), JSON_ACCEPT)?,
        "the list of releases",
    )?;
    list.as_array()
        .into_iter()
        .flatten()
        .find(|found| found.get("tag_name").and_then(Value::as_str) == Some(version))
        .cloned()
        .ok_or_else(|| {
            ReleaseError(format!(
                "there is no release {version} (see {RELEASES_PAGE})"
            ))
        })
}

fn asset<'a>(found: &'a Value, name: &str) -> Result<&'a Value, ReleaseError> {
    found
        .get("assets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|asset| asset.get("name").and_then(Value::as_str) == Some(name))
        .ok_or_else(|| ReleaseError(format!("the release {} has no file {name}", tag(found))))
}

fn download_asset(fetch: &dyn Fetch, asset: &Value) -> Result<Vec<u8>, ReleaseError> {
    // The API URL of the asset also works for a draft release
    let url = asset.get("url").and_then(Value::as_str).unwrap_or("");
    fetch.fetch(url, ASSET_ACCEPT)
}

/// The manifest.json of the release, checked against its tag.
pub fn manifest(fetch: &dyn Fetch, found: &Value) -> Result<Value, ReleaseError> {
    let data = json(&download_asset(fetch, asset(found, MANIFEST)?)?, MANIFEST)?;
    let format = data.get("format");
    // As Python compares the numbers: 1.0 is format 1 too
    if format.and_then(Value::as_f64) != Some(MANIFEST_FORMAT as f64)
        || format.is_some_and(Value::is_boolean)
    {
        return Err(ReleaseError(format!(
            "{MANIFEST} of {} has format {}, but this mupp reads format {MANIFEST_FORMAT}: update mupp",
            tag(found),
            text(format)
        )));
    }
    if data.get("version") != found.get("tag_name") {
        return Err(ReleaseError(format!(
            "{MANIFEST} has version {}, but the release is {}",
            text(data.get("version")),
            tag(found)
        )));
    }
    Ok(data)
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|item| text(Some(item)))
        .collect()
}

/// The image entry of the manifest for the probe. The order of the personalities is not important.
pub fn select<'a, S: AsRef<str>>(
    data: &'a Value,
    board: &str,
    image_type: &str,
    personalities: &[S],
) -> Result<&'a Value, ReleaseError> {
    let mut wanted: Vec<&str> = personalities.iter().map(AsRef::as_ref).collect();
    wanted.sort_unstable();
    data.get("images")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|entry| {
            let mut found = strings(entry.get("personalities"));
            found.sort_unstable();
            entry.get("board").and_then(Value::as_str) == Some(board)
                && entry.get("image_type").and_then(Value::as_str) == Some(image_type)
                && found == wanted
        })
        .ok_or_else(|| {
            ReleaseError(format!(
                "the release {} has no {image_type} image for {board} with the personalities {}",
                text(data.get("version")),
                personalities
                    .iter()
                    .map(AsRef::as_ref)
                    .collect::<Vec<_>>()
                    .join("+")
            ))
        })
}

/// The value of an environment variable, None when it is not set or empty.
fn environment(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// The home directory, as `os.path.expanduser("~")` of Python finds it: HOME (USERPROFILE on Windows), else the
/// password database. Empty when there is none.
fn home() -> PathBuf {
    std::env::home_dir().unwrap_or_default()
}

/// The directory of the downloaded images.
pub fn cache_dir() -> PathBuf {
    let base = if cfg!(windows) {
        environment("LOCALAPPDATA").unwrap_or_else(|| home().join("AppData").join("Local"))
    } else if cfg!(target_os = "macos") {
        home().join("Library").join("Caches")
    } else {
        environment("XDG_CACHE_HOME").unwrap_or_else(|| home().join(".cache"))
    };
    base.join("openmupp")
}

fn sha256(data: &[u8]) -> String {
    crate::probe::hex(&Sha256::digest(data))
}

/// True when name is one file name, with no directory part.
fn is_file_name(name: &str) -> bool {
    !name.is_empty() && Path::new(name).file_name().and_then(|n| n.to_str()) == Some(name)
}

/// The path of the image of the manifest entry in the cache directory (None: [`cache_dir`]). Downloads it when the
/// cache has no good copy.
pub fn download(
    fetch: &dyn Fetch,
    found: &Value,
    entry: &Value,
    directory: Option<&Path>,
) -> Result<PathBuf, ReleaseError> {
    let name = entry.get("file").and_then(Value::as_str).unwrap_or("");
    // The manifest and the release come from the network: no path in the names
    if !is_file_name(name) {
        return Err(ReleaseError(format!(
            "bad file name in {MANIFEST}: {}",
            crate::image::py_repr(name)
        )));
    }
    let version = tag(found);
    if !is_file_name(&version) {
        return Err(ReleaseError(format!(
            "bad release tag {}",
            crate::image::py_repr(&version)
        )));
    }
    let directory = directory
        .map_or_else(cache_dir, Path::to_path_buf)
        .join(version);
    let path = directory.join(name);
    let expected = entry.get("sha256").and_then(Value::as_str);
    if let Ok(cached) = fs::read(&path)
        && Some(sha256(&cached).as_str()) == expected
    {
        return Ok(path);
    }
    let data = download_asset(fetch, asset(found, name)?)?;
    if entry.get("size").and_then(Value::as_u64) != Some(data.len() as u64) {
        return Err(ReleaseError(format!(
            "{name} has {} bytes, but {MANIFEST} gives {}",
            data.len(),
            text(entry.get("size"))
        )));
    }
    if Some(sha256(&data).as_str()) != expected {
        return Err(ReleaseError(format!(
            "the SHA-256 of {name} is not the SHA-256 in {MANIFEST}"
        )));
    }
    let mut temporary = path.clone().into_os_string();
    temporary.push(".part");
    fs::create_dir_all(&directory)
        .and_then(|()| fs::write(&temporary, &data))
        .and_then(|()| fs::rename(&temporary, &path))
        .map_err(|error| ReleaseError(format!("cannot write {}: {error}", path.display())))?;
    Ok(path)
}
