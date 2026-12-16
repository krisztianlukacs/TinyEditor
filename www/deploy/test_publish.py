#!/usr/bin/env python3
"""Tests for publish-release.sh and make-latest.py (Linux, temp directories only).

    python3 www/deploy/test_publish.py
"""
import hashlib
import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
COMMIT = "ab" * 20


def make_release(checkout: Path, version: str, payload: bytes = None, **override):
    d = checkout / "incoming" / version
    d.mkdir(parents=True)
    name = f"TinyEditor-{version}-macos-arm64.dmg"
    data = payload if payload is not None else f"dmg {version}".encode() * 100
    (d / name).write_bytes(data)
    sha = hashlib.sha256(data).hexdigest()
    (d / "SHA256SUMS").write_text(f"{sha}  {name}\n")
    rel = {
        "product": "TinyEditor", "version": version, "released_at": f"2026-12-{int(version.split('.')[1]) + 10:02d}T12:00:00Z",
        "commit": COMMIT, "min_macos": "11.0",
        "files": [{"platform": "macos", "arch": "arm64", "name": name,
                   "url": f"/download/files/{version}/{name}", "size": len(data), "sha256": sha}],
    }
    rel.update(override)
    (d / "release.json").write_text(json.dumps(rel))
    return d


class PublishTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.co = Path(self.tmp.name)
        (self.co / "www" / "site" / "download" / "files").mkdir(parents=True)
        self.files = self.co / "www" / "site" / "download" / "files"

    def tearDown(self):
        self.tmp.cleanup()

    def publish(self, version):
        env = dict(os.environ, TE_CHECKOUT=str(self.co))
        return subprocess.run(["bash", str(HERE / "publish-release.sh"), version], env=env, capture_output=True, text=True)

    def latest(self):
        return json.loads((self.files / "latest.json").read_text())

    def test_first_release(self):
        make_release(self.co, "0.1.0")
        r = self.publish("0.1.0")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("RESULT: OK", r.stdout)
        lj = self.latest()
        self.assertEqual(lj["version"], "0.1.0")
        self.assertEqual(lj["previous"], [])
        self.assertEqual(lj["product"], "TinyEditor")
        self.assertTrue((self.files / "0.1.0" / "TinyEditor-0.1.0-macos-arm64.dmg").is_file())
        self.assertFalse((self.co / "incoming" / "0.1.0").exists())
        self.assertEqual([p.name for p in self.files.iterdir() if p.name.startswith(".")], [], "no temp files left")

    def test_previous_and_prune_order(self):
        for v in ("0.1.0", "0.2.0", "0.10.0", "0.3.0"):
            make_release(self.co, v)
            r = self.publish(v)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        lj = self.latest()
        self.assertEqual(lj["version"], "0.10.0", "numeric, not lexical, version order")
        self.assertEqual([p["version"] for p in lj["previous"]], ["0.3.0", "0.2.0"])
        self.assertFalse((self.files / "0.1.0").exists(), "oldest pruned, keeping 3")
        for p in lj["previous"]:
            self.assertTrue(p["files"] and "sha256" in p["files"][0])

    def test_republish_refused(self):
        make_release(self.co, "0.1.0")
        self.assertEqual(self.publish("0.1.0").returncode, 0)
        before = (self.files / "latest.json").read_text()
        make_release(self.co, "0.1.0", payload=b"other")
        r = self.publish("0.1.0")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("already published", r.stdout)
        self.assertEqual((self.files / "latest.json").read_text(), before)

    def test_tampered_file_refused(self):
        d = make_release(self.co, "0.1.0")
        (d / "TinyEditor-0.1.0-macos-arm64.dmg").write_bytes(b"tampered")
        r = self.publish("0.1.0")
        self.assertNotEqual(r.returncode, 0)
        self.assertFalse((self.files / "latest.json").exists())
        self.assertTrue(d.exists(), "stays in incoming")

    def test_bad_release_json_moves_back(self):
        make_release(self.co, "0.1.0")
        self.assertEqual(self.publish("0.1.0").returncode, 0)
        before = (self.files / "latest.json").read_text()
        d = make_release(self.co, "0.2.0", min_macos="x")
        r = self.publish("0.2.0")
        self.assertNotEqual(r.returncode, 0)
        self.assertEqual((self.files / "latest.json").read_text(), before, "latest.json untouched")
        self.assertTrue(d.exists(), "moved back to incoming")
        self.assertFalse((self.files / "0.2.0").exists())

    def test_wrong_url_refused(self):
        make_release(self.co, "0.1.0", files=[{"platform": "macos", "arch": "arm64", "name": "x.dmg", "url": "https://evil/x.dmg", "size": 1, "sha256": "0" * 64}])
        self.assertNotEqual(self.publish("0.1.0").returncode, 0)

    def test_bad_version_arg(self):
        self.assertNotEqual(self.publish("1.2").returncode, 0)
        self.assertNotEqual(self.publish("0.9.0").returncode, 0)  # nothing uploaded


if __name__ == "__main__":
    unittest.main(verbosity=2)
