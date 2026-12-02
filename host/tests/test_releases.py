# SPDX-License-Identifier: GPL-3.0-or-later

"""Tests of openmupp.releases with a fake GitHub API: no network access."""

import hashlib
import json
import os
import tempfile
import unittest
import urllib.error
import urllib.request
from unittest import mock

from openmupp import releases

VERSION = "v0.16.0"
MINI_DUAL = b"mini dual image"
V1_DAP = b"openmuppv1 cmsis-dap image"


def entry(board, personalities, data):
    name = "openmupp-%s-%s-app-8k-Release-%s.bin" % (board, "dual" if len(personalities) > 1 else "cmsis-dap", VERSION)
    return {"file": name, "board": board, "personalities": personalities, "default_personality": personalities[0],
            "image_type": "app-8k", "start_address": "0x08002000", "size": len(data), "sha256": hashlib.sha256(data).hexdigest()}


class FakeGitHub:
    """The API of the releases: the URL of each answer. Each fetch is in self.fetched."""

    def __init__(self, version=VERSION, manifest=None, files=None, draft=False):
        self.files = files if files is not None else {
            entry("mini", ["versaloon", "cmsis-dap"], MINI_DUAL)["file"]: MINI_DUAL,
            entry("openmuppv1", ["cmsis-dap"], V1_DAP)["file"]: V1_DAP,
        }
        if manifest is None:
            manifest = {"format": 1, "version": version, "images": [
                entry("mini", ["versaloon", "cmsis-dap"], MINI_DUAL), entry("openmuppv1", ["cmsis-dap"], V1_DAP)]}
        self.files[releases.MANIFEST] = json.dumps(manifest).encode()
        self.release = {"tag_name": version, "draft": draft, "assets": [
            {"name": name, "url": "%s/releases/assets/%d" % (releases.API, number)} for number, name in enumerate(self.files)]}
        self.answers = {"%s/releases/assets/%d" % (releases.API, number): data for number, data in enumerate(self.files.values())}
        self.answers[releases.API + "/releases?per_page=100"] = json.dumps([{"tag_name": "v0.15.0", "assets": []}, self.release]).encode()
        if not draft:
            self.answers[releases.API + "/releases/latest"] = json.dumps(self.release).encode()
        self.fetched = []

    def fetch(self, url, accept="application/vnd.github+json"):
        self.fetched.append(url)
        if url not in self.answers:
            raise releases.ReleaseError("GitHub refused %s: HTTP 404 Not Found" % url)
        return self.answers[url]

    def patch(self):
        return mock.patch.object(releases, "fetch", self.fetch)


class ReleasesTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.cache = temp.name

    def test_latest_release_to_the_cache(self):
        github = FakeGitHub()
        with github.patch():
            found = releases.release()
            data = releases.manifest(found)
            image = releases.select(data, "mini", "app-8k", ["cmsis-dap", "versaloon"])
            path = releases.download(found, image, self.cache)
        self.assertEqual(path, os.path.join(self.cache, VERSION, image["file"]))
        with open(path, "rb") as cached:
            self.assertEqual(cached.read(), MINI_DUAL)
        self.assertFalse(os.path.exists(path + ".part"))

    def test_good_cached_image_is_not_downloaded_again(self):
        github = FakeGitHub()
        with github.patch():
            found = releases.release()
            image = releases.select(releases.manifest(found), "openmuppv1", "app-8k", ["cmsis-dap"])
            path = releases.download(found, image, self.cache)
            count = len(github.fetched)
            self.assertEqual(releases.download(found, image, self.cache), path)
            self.assertEqual(len(github.fetched), count)
            # A changed copy is downloaded again
            with open(path, "wb") as cached:
                cached.write(b"bad")
            releases.download(found, image, self.cache)
            self.assertEqual(len(github.fetched), count + 1)
        with open(path, "rb") as cached:
            self.assertEqual(cached.read(), V1_DAP)

    def test_draft_release_by_version(self):
        github = FakeGitHub(draft=True)
        with github.patch():
            self.assertEqual(releases.release(VERSION)["tag_name"], VERSION)
            with self.assertRaisesRegex(releases.ReleaseError, "there is no release v9.9.9"):
                releases.release("v9.9.9")
            with self.assertRaisesRegex(releases.ReleaseError, "HTTP 404"):
                releases.release()

    def test_bad_sha256_is_not_kept(self):
        image = entry("openmuppv1", ["cmsis-dap"], V1_DAP)
        github = FakeGitHub(files={image["file"]: b"x" * len(V1_DAP)})
        with github.patch():
            found = releases.release()
            with self.assertRaisesRegex(releases.ReleaseError, "SHA-256"):
                releases.download(found, image, self.cache)
        self.assertFalse(os.path.exists(os.path.join(self.cache, VERSION, image["file"])))

    def test_bad_size(self):
        image = entry("openmuppv1", ["cmsis-dap"], V1_DAP)
        github = FakeGitHub(files={image["file"]: V1_DAP + b"x"})
        with github.patch(), self.assertRaisesRegex(releases.ReleaseError, "bytes"):
            releases.download(releases.release(), image, self.cache)

    def test_file_name_with_a_path_is_refused(self):
        github = FakeGitHub()
        for name in ("../evil.bin", "sub/evil.bin", ""):
            with github.patch(), self.assertRaisesRegex(releases.ReleaseError, "bad file name"):
                releases.download(releases.release(), dict(entry("mini", ["cmsis-dap"], MINI_DUAL), file=name), self.cache)

    def test_no_image_for_the_probe(self):
        with FakeGitHub().patch():
            data = releases.manifest(releases.release())
        with self.assertRaisesRegex(releases.ReleaseError, "no app-8k image for stlinkv21"):
            releases.select(data, "stlinkv21", "app-8k", ["cmsis-dap"])
        with self.assertRaisesRegex(releases.ReleaseError, "personalities versaloon"):
            releases.select(data, "mini", "app-8k", ["versaloon"])

    def test_manifest_checks(self):
        with FakeGitHub(manifest={"format": 2, "version": VERSION, "images": []}).patch():
            with self.assertRaisesRegex(releases.ReleaseError, "format 2.*update mupp"):
                releases.manifest(releases.release())
        with FakeGitHub(manifest={"format": 1, "version": "v0.15.0", "images": []}).patch():
            with self.assertRaisesRegex(releases.ReleaseError, "version v0.15.0, but the release is v0.16.0"):
                releases.manifest(releases.release())
        github = FakeGitHub()
        del github.release["assets"][-1]
        with mock.patch.object(releases, "fetch", lambda url, accept=None: json.dumps(github.release).encode()):
            with self.assertRaisesRegex(releases.ReleaseError, "no file manifest.json"):
                releases.manifest(releases.release())

    def test_no_network_tells_to_use_file(self):
        opener = mock.Mock()
        opener.open.side_effect = urllib.error.URLError("Name or service not known")
        with mock.patch.object(urllib.request, "build_opener", return_value=opener):
            with self.assertRaisesRegex(releases.ReleaseError, "cannot connect to GitHub.*use --file"):
                releases.release()

    def test_token(self):
        opener = mock.MagicMock()
        opener.open.return_value.__enter__.return_value.read.return_value = b"{}"
        with mock.patch.object(urllib.request, "build_opener", return_value=opener), mock.patch.dict(os.environ, {"GITHUB_TOKEN": "secret"}):
            releases.fetch(releases.API + "/releases/latest")
        self.assertEqual(opener.open.call_args[0][0].get_header("Authorization"), "Bearer secret")

    def test_redirect_to_another_host_drops_the_token(self):
        handler = releases._RedirectHandler()
        request = urllib.request.Request(releases.API + "/releases/assets/1", headers={"Authorization": "Bearer secret"})
        other = handler.redirect_request(request, None, 302, "Found", {}, "https://objects.githubusercontent.com/x")
        self.assertIsNone(other.get_header("Authorization"))
        same = handler.redirect_request(request, None, 302, "Found", {}, releases.API + "/releases/assets/2")
        self.assertEqual(same.get_header("Authorization"), "Bearer secret")


if __name__ == "__main__":
    unittest.main()
