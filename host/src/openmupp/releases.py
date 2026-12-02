# SPDX-License-Identifier: GPL-3.0-or-later
"""The firmware of the GitHub Releases for "mupp update latest" (docs/firmware-update.md, "Update from the releases").

release() reads the latest release, or the release of one tag, from the
GitHub API. manifest() reads its manifest.json (docs/development.md,
"Release"). select() finds the image for the board, the image type and the
personalities of the probe. download() puts the image in the cache directory
and checks its size and its SHA-256.

The environment variable GITHUB_TOKEN gives access to a draft release, for
the test of a release before a person publishes it.
"""

import hashlib
import json
import os
import sys
import urllib.error
import urllib.parse
import urllib.request

REPOSITORY = "OpenMUPP/OpenMUPP"
API = "https://api.github.com/repos/" + REPOSITORY
RELEASES_PAGE = "https://github.com/%s/releases" % REPOSITORY
MANIFEST = "manifest.json"
MANIFEST_FORMAT = 1
TIMEOUT_S = 30


class ReleaseError(Exception):
    """No release, no manifest or no image for the probe, or a bad download."""


class _RedirectHandler(urllib.request.HTTPRedirectHandler):
    # GitHub sends an asset from another host, which refuses the token
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        new = super().redirect_request(req, fp, code, msg, headers, newurl)
        if new is not None and urllib.parse.urlsplit(newurl).netloc != urllib.parse.urlsplit(req.full_url).netloc:
            new.remove_header("Authorization")
        return new


def fetch(url, accept="application/vnd.github+json"):
    """The body of a GET request. Raises ReleaseError."""
    request = urllib.request.Request(url, headers={"Accept": accept, "User-Agent": "openmupp"})
    token = os.environ.get("GITHUB_TOKEN")
    if token:
        request.add_header("Authorization", "Bearer " + token)
    try:
        with urllib.request.build_opener(_RedirectHandler).open(request, timeout=TIMEOUT_S) as response:
            return response.read()
    except urllib.error.HTTPError as error:
        raise ReleaseError("GitHub refused %s: HTTP %d %s" % (url, error.code, error.reason))
    except (urllib.error.URLError, OSError) as error:
        raise ReleaseError("cannot connect to GitHub (%s). Download the image from %s and use --file" % (
            getattr(error, "reason", error), RELEASES_PAGE))


def _json(data, what):
    try:
        return json.loads(data)
    except ValueError as error:
        raise ReleaseError("%s is not valid JSON: %s" % (what, error))


def release(version=None):
    """The GitHub release (API JSON) with the tag version, or the latest release."""
    if version is None:
        return _json(fetch(API + "/releases/latest"), "the latest release")
    # Only the list has the drafts. The first 100 releases are sufficient for many years.
    for found in _json(fetch(API + "/releases?per_page=100"), "the list of releases"):
        if found.get("tag_name") == version:
            return found
    raise ReleaseError("there is no release %s (see %s)" % (version, RELEASES_PAGE))


def _asset(found, name):
    for asset in found.get("assets", []):
        if asset.get("name") == name:
            return asset
    raise ReleaseError("the release %s has no file %s" % (found.get("tag_name"), name))


def _download(asset):
    # The API URL of the asset also works for a draft release
    return fetch(asset["url"], accept="application/octet-stream")


def manifest(found):
    """The manifest.json of the release, checked against its tag."""
    data = _json(_download(_asset(found, MANIFEST)), MANIFEST)
    if not isinstance(data, dict) or data.get("format") != MANIFEST_FORMAT:
        raise ReleaseError("%s of %s has format %s, but this mupp reads format %d: update mupp" % (
            MANIFEST, found.get("tag_name"), data.get("format") if isinstance(data, dict) else None, MANIFEST_FORMAT))
    if data.get("version") != found.get("tag_name"):
        raise ReleaseError("%s has version %s, but the release is %s" % (MANIFEST, data.get("version"), found.get("tag_name")))
    return data


def select(data, board, image_type, personalities):
    """The image entry of the manifest for the probe. The order of the personalities is not important."""
    for entry in data.get("images", []):
        if (entry.get("board"), entry.get("image_type")) == (board, image_type) and sorted(entry.get("personalities", [])) == sorted(personalities):
            return entry
    raise ReleaseError("the release %s has no %s image for %s with the personalities %s" % (
        data.get("version"), image_type, board, "+".join(personalities)))


def cache_dir():
    """The directory of the downloaded images."""
    if sys.platform == "win32":
        base = os.environ.get("LOCALAPPDATA") or os.path.expanduser(os.path.join("~", "AppData", "Local"))
    elif sys.platform == "darwin":
        base = os.path.expanduser(os.path.join("~", "Library", "Caches"))
    else:
        base = os.environ.get("XDG_CACHE_HOME") or os.path.expanduser(os.path.join("~", ".cache"))
    return os.path.join(base, "openmupp")


def _sha256(data):
    return hashlib.sha256(data).hexdigest()


def download(found, entry, directory=None):
    """The path of the image of the manifest entry in the cache. Downloads it when the cache has no good copy."""
    name = entry.get("file", "")
    # The manifest comes from the network: no path in the name
    if not name or os.path.basename(name) != name or name in (".", ".."):
        raise ReleaseError("bad file name in %s: %r" % (MANIFEST, name))
    directory = os.path.join(directory or cache_dir(), found["tag_name"])
    path = os.path.join(directory, name)
    try:
        with open(path, "rb") as cached:
            if _sha256(cached.read()) == entry.get("sha256"):
                return path
    except OSError:
        pass
    data = _download(_asset(found, name))
    if len(data) != entry.get("size"):
        raise ReleaseError("%s has %d bytes, but %s gives %s" % (name, len(data), MANIFEST, entry.get("size")))
    if _sha256(data) != entry.get("sha256"):
        raise ReleaseError("the SHA-256 of %s is not the SHA-256 in %s" % (name, MANIFEST))
    try:
        os.makedirs(directory, exist_ok=True)
        temporary = path + ".part"
        with open(temporary, "wb") as cached:
            cached.write(data)
        os.replace(temporary, path)
    except OSError as error:
        raise ReleaseError("cannot write %s: %s" % (path, error))
    return path
