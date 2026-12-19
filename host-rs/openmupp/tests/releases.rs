// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of openmupp::releases with a fake GitHub API: no network access. Port of host/tests/test_releases.py. The
//! tests of the HTTP client use a local HTTP server.

use openmupp::releases::fake::{FakeGitHub, MINI_DUAL, V1_DAP, VERSION, entry, file_name};
use openmupp::releases::{self, Fetch, GitHub, ReleaseError};
use serde_json::json;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::mpsc;
use std::thread;

fn cache() -> tempdir::TempDir {
    tempdir::TempDir::new()
}

/// A temporary directory, removed at the end of the test.
mod tempdir {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    pub struct TempDir(PathBuf);

    impl TempDir {
        pub fn new() -> TempDir {
            static COUNT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "openmupp-releases-test-{}-{}",
                std::process::id(),
                COUNT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).unwrap();
            TempDir(path)
        }

        pub fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

fn error_text<T: std::fmt::Debug>(result: Result<T, ReleaseError>) -> String {
    result.unwrap_err().0
}

#[test]
fn latest_release_to_the_cache() {
    let cache = cache();
    let github = FakeGitHub::standard();
    let found = releases::release(&github, None).unwrap();
    let data = releases::manifest(&github, &found).unwrap();
    let image = releases::select(&data, "mini", "app-8k", &["cmsis-dap", "versaloon"]).unwrap();
    let path = releases::download(&github, &found, image, Some(cache.path())).unwrap();
    assert_eq!(path, cache.path().join(VERSION).join(file_name(image)));
    assert_eq!(std::fs::read(&path).unwrap(), MINI_DUAL);
    let mut part = path.clone().into_os_string();
    part.push(".part");
    assert!(!Path::new(&part).exists());
}

#[test]
fn good_cached_image_is_not_downloaded_again() {
    let cache = cache();
    let github = FakeGitHub::standard();
    let found = releases::release(&github, None).unwrap();
    let data = releases::manifest(&github, &found).unwrap();
    let image = releases::select(&data, "openmuppv1", "app-8k", &["cmsis-dap"]).unwrap();
    let path = releases::download(&github, &found, image, Some(cache.path())).unwrap();
    let count = github.fetched().len();
    assert_eq!(
        releases::download(&github, &found, image, Some(cache.path())).unwrap(),
        path
    );
    assert_eq!(github.fetched().len(), count);
    // A changed copy is downloaded again
    std::fs::write(&path, b"bad").unwrap();
    releases::download(&github, &found, image, Some(cache.path())).unwrap();
    assert_eq!(github.fetched().len(), count + 1);
    assert_eq!(std::fs::read(&path).unwrap(), V1_DAP);
}

#[test]
fn draft_release_by_version() {
    let github = FakeGitHub::new(VERSION, None, None, true);
    assert_eq!(
        releases::release(&github, Some(VERSION)).unwrap()["tag_name"],
        VERSION
    );
    assert!(
        error_text(releases::release(&github, Some("v9.9.9")))
            .contains("there is no release v9.9.9")
    );
    assert!(error_text(releases::release(&github, None)).contains("HTTP 404"));
}

#[test]
fn bad_sha256_is_not_kept() {
    let cache = cache();
    let image = entry("openmuppv1", &["cmsis-dap"], V1_DAP);
    let github = FakeGitHub::new(
        VERSION,
        None,
        Some(vec![(file_name(&image), vec![b'x'; V1_DAP.len()])]),
        false,
    );
    let found = releases::release(&github, None).unwrap();
    let text = error_text(releases::download(
        &github,
        &found,
        &image,
        Some(cache.path()),
    ));
    assert!(text.contains("SHA-256"), "{text}");
    assert!(!cache.path().join(VERSION).join(file_name(&image)).exists());
}

#[test]
fn bad_size() {
    let cache = cache();
    let image = entry("openmuppv1", &["cmsis-dap"], V1_DAP);
    let github = FakeGitHub::new(
        VERSION,
        None,
        Some(vec![(file_name(&image), [V1_DAP, b"x"].concat())]),
        false,
    );
    let found = releases::release(&github, None).unwrap();
    let text = error_text(releases::download(
        &github,
        &found,
        &image,
        Some(cache.path()),
    ));
    assert!(text.contains("bytes"), "{text}");
}

#[test]
fn file_name_with_a_path_is_refused() {
    let cache = cache();
    let github = FakeGitHub::standard();
    let found = releases::release(&github, None).unwrap();
    for name in ["../evil.bin", "sub/evil.bin", "", ".", ".."] {
        let mut image = entry("mini", &["cmsis-dap"], MINI_DUAL);
        image["file"] = json!(name);
        let text = error_text(releases::download(
            &github,
            &found,
            &image,
            Some(cache.path()),
        ));
        assert!(text.contains("bad file name"), "{name}: {text}");
    }
}

#[test]
fn tag_with_a_path_is_refused() {
    let cache = cache();
    let github = FakeGitHub::new("../v0.16.0", None, None, false);
    let found = releases::release(&github, None).unwrap();
    let image = entry("mini", &["versaloon", "cmsis-dap"], MINI_DUAL);
    let text = error_text(releases::download(
        &github,
        &found,
        &image,
        Some(cache.path()),
    ));
    assert!(text.contains("bad release tag"), "{text}");
}

#[test]
fn no_image_for_the_probe() {
    let github = FakeGitHub::standard();
    let data = releases::manifest(&github, &releases::release(&github, None).unwrap()).unwrap();
    assert!(
        error_text(releases::select(
            &data,
            "stlinkv21",
            "app-8k",
            &["cmsis-dap"]
        ))
        .contains("no app-8k image for stlinkv21")
    );
    assert!(
        error_text(releases::select(&data, "mini", "app-8k", &["versaloon"]))
            .contains("personalities versaloon")
    );
}

#[test]
fn manifest_checks() {
    let github = FakeGitHub::new(
        VERSION,
        Some(json!({"format": 2, "version": VERSION, "images": []})),
        None,
        false,
    );
    let text = error_text(releases::manifest(
        &github,
        &releases::release(&github, None).unwrap(),
    ));
    assert!(
        text.contains("format 2") && text.ends_with("update mupp"),
        "{text}"
    );
    let github = FakeGitHub::new(
        VERSION,
        Some(json!({"format": 1, "version": "v0.15.0", "images": []})),
        None,
        false,
    );
    let text = error_text(releases::manifest(
        &github,
        &releases::release(&github, None).unwrap(),
    ));
    assert!(
        text.contains("version v0.15.0, but the release is v0.16.0"),
        "{text}"
    );
    let mut github = FakeGitHub::standard();
    github.remove_asset(releases::MANIFEST);
    let text = error_text(releases::manifest(
        &github,
        &releases::release(&github, None).unwrap(),
    ));
    assert!(text.contains("no file manifest.json"), "{text}");
}

#[test]
fn bad_json() {
    struct Broken;
    impl Fetch for Broken {
        fn fetch(&self, _url: &str, _accept: &str) -> Result<Vec<u8>, ReleaseError> {
            Ok(b"{".to_vec())
        }
    }
    let text = error_text(releases::release(&Broken, None));
    assert!(
        text.starts_with("the latest release is not valid JSON"),
        "{text}"
    );
}

#[test]
fn cache_dir_is_named_openmupp() {
    assert!(releases::cache_dir().ends_with("openmupp"));
}

/// A local HTTP server that gives one response for each response in the list. Sends the request head of each
/// connection to the channel.
fn serve(responses: Vec<String>) -> (String, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("127.0.0.1:{}", listener.local_addr().unwrap().port());
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        for response in responses {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            let mut head = String::new();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
                head.push_str(&line);
            }
            sender.send(head).unwrap();
            let mut stream = reader.into_inner();
            stream.write_all(response.as_bytes()).unwrap();
        }
    });
    (address, receiver)
}

fn ok(body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

/// The value of a header in a request head, case-insensitive.
fn header(head: &str, name: &str) -> Option<String> {
    head.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.eq_ignore_ascii_case(name)
            .then(|| value.trim().to_owned())
    })
}

#[test]
fn http_client() {
    let (address, heads) = serve(vec![ok("{}"), ok("{}")]);
    let github = GitHub::with_token(Some(String::new()));
    let url = format!("http://{address}/repos/x/releases/latest");
    assert_eq!(github.fetch(&url, releases::JSON_ACCEPT).unwrap(), b"{}");
    let head = heads.recv().unwrap();
    assert_eq!(
        header(&head, "accept").as_deref(),
        Some(releases::JSON_ACCEPT)
    );
    assert_eq!(header(&head, "user-agent").as_deref(), Some("openmupp"));
    assert_eq!(header(&head, "authorization"), None);

    let github = GitHub::with_token(Some("secret".to_owned()));
    github.fetch(&url, releases::JSON_ACCEPT).unwrap();
    assert_eq!(
        header(&heads.recv().unwrap(), "authorization").as_deref(),
        Some("Bearer secret")
    );

    // A redirect to another host drops the token: 127.0.0.1 and localhost are different hosts
    let (other, other_heads) = serve(vec![ok("asset")]);
    let other_port = other.rsplit(':').next().unwrap().to_owned();
    let redirect = format!(
        "HTTP/1.1 302 Found\r\nLocation: http://localhost:{other_port}/x\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    let (address, heads) = serve(vec![redirect]);
    let url = format!("http://{address}/repos/x/releases/assets/1");
    assert_eq!(
        github.fetch(&url, releases::ASSET_ACCEPT).unwrap(),
        b"asset"
    );
    assert_eq!(
        header(&heads.recv().unwrap(), "authorization").as_deref(),
        Some("Bearer secret")
    );
    assert_eq!(header(&other_heads.recv().unwrap(), "authorization"), None);

    // An HTTP error gives the status and the reason
    let (address, _heads) = serve(vec![
        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned(),
    ]);
    let url = format!("http://{address}/missing");
    assert_eq!(
        error_text(github.fetch(&url, releases::JSON_ACCEPT)),
        format!("GitHub refused {url}: HTTP 404 Not Found")
    );

    // No server: the error tells to use --file
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let text =
        error_text(github.fetch(&format!("http://127.0.0.1:{port}/"), releases::JSON_ACCEPT));
    assert!(
        text.starts_with("cannot connect to GitHub (") && text.ends_with("and use --file"),
        "{text}"
    );
}
