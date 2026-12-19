// SPDX-License-Identifier: GPL-3.0-or-later
//! A fake GitHub API of the releases for the tests: no network access. Port of `FakeGitHub` in
//! `host/tests/test_releases.py`.

use super::{API, Fetch, MANIFEST, ReleaseError, sha256};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Mutex;

pub const VERSION: &str = "v0.16.0";
pub const MINI_DUAL: &[u8] = b"mini dual image";
pub const V1_DAP: &[u8] = b"openmuppv1 cmsis-dap image";

/// The manifest entry of an image of release [`VERSION`].
pub fn entry(board: &str, personalities: &[&str], data: &[u8]) -> Value {
    let kind = if personalities.len() > 1 {
        "dual"
    } else {
        "cmsis-dap"
    };
    json!({
        "file": format!("openmupp-{board}-{kind}-app-8k-Release-{VERSION}.bin"),
        "board": board,
        "personalities": personalities,
        "default_personality": personalities[0],
        "image_type": "app-8k",
        "start_address": "0x08002000",
        "size": data.len(),
        "sha256": sha256(data),
    })
}

/// The file name of a manifest entry.
pub fn file_name(entry: &Value) -> String {
    entry["file"].as_str().unwrap_or("").to_owned()
}

/// The answers of the API, by URL. Each fetch is in [`FakeGitHub::fetched`].
pub struct FakeGitHub {
    answers: HashMap<String, Vec<u8>>,
    release: Value,
    fetched: Mutex<Vec<String>>,
}

impl FakeGitHub {
    /// A release with the tag version, the files and manifest.json. None: the images of mini (dual) and openmuppv1
    /// (cmsis-dap) of [`VERSION`], and their manifest. A draft is not the latest release.
    pub fn new(
        version: &str,
        manifest: Option<Value>,
        files: Option<Vec<(String, Vec<u8>)>>,
        draft: bool,
    ) -> FakeGitHub {
        let mini = entry("mini", &["versaloon", "cmsis-dap"], MINI_DUAL);
        let v1 = entry("openmuppv1", &["cmsis-dap"], V1_DAP);
        let mut files = files.unwrap_or_else(|| {
            vec![
                (file_name(&mini), MINI_DUAL.to_vec()),
                (file_name(&v1), V1_DAP.to_vec()),
            ]
        });
        let manifest = manifest
            .unwrap_or_else(|| json!({"format": 1, "version": version, "images": [mini, v1]}));
        files.push((MANIFEST.to_owned(), manifest.to_string().into_bytes()));
        let url = |number: usize| format!("{API}/releases/assets/{number}");
        let assets: Vec<Value> = files
            .iter()
            .enumerate()
            .map(|(number, (name, _))| json!({"name": name, "url": url(number)}))
            .collect();
        let answers: HashMap<String, Vec<u8>> = files
            .into_iter()
            .enumerate()
            .map(|(number, (_, data))| (url(number), data))
            .collect();
        let mut github = FakeGitHub {
            answers,
            release: json!({"tag_name": version, "draft": draft, "assets": assets}),
            fetched: Mutex::new(Vec::new()),
        };
        github.publish(draft);
        github
    }

    /// The fake of the standard release [`VERSION`].
    pub fn standard() -> FakeGitHub {
        FakeGitHub::new(VERSION, None, None, false)
    }

    fn publish(&mut self, draft: bool) {
        let list = json!([{"tag_name": "v0.15.0", "assets": []}, self.release]);
        self.answers.insert(
            format!("{API}/releases?per_page=100"),
            list.to_string().into_bytes(),
        );
        let latest = format!("{API}/releases/latest");
        if draft {
            self.answers.remove(&latest);
        } else {
            self.answers
                .insert(latest, self.release.to_string().into_bytes());
        }
    }

    /// Removes a file from the list of files of the release (the file stays at its URL).
    pub fn remove_asset(&mut self, name: &str) {
        let draft = self.release["draft"].as_bool().unwrap_or(false);
        if let Some(assets) = self.release["assets"].as_array_mut() {
            assets.retain(|asset| asset["name"] != name);
        }
        self.publish(draft);
    }

    /// The URLs of the fetches until now.
    pub fn fetched(&self) -> Vec<String> {
        self.fetched.lock().unwrap().clone()
    }
}

impl Fetch for FakeGitHub {
    fn fetch(&self, url: &str, _accept: &str) -> Result<Vec<u8>, ReleaseError> {
        self.fetched.lock().unwrap().push(url.to_owned());
        self.answers
            .get(url)
            .cloned()
            .ok_or_else(|| ReleaseError(format!("GitHub refused {url}: HTTP 404 Not Found")))
    }
}
