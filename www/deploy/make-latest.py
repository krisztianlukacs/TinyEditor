#!/usr/bin/env python3
"""Rebuild download/files/latest.json from the published release directories.

    make-latest.py <files_dir> [--keep N]

<files_dir>/<version>/ holds the release files, SHA256SUMS and release.json.
The newest version becomes the top level of latest.json, the other kept
versions (newest first) go into "previous". latest.json is written atomically
(temp file + rename) and only after every file was checked against its size and
SHA-256. Versions beyond the newest N are deleted AFTER latest.json no longer
lists them. Standard library only. Exit non-zero on any problem."""
import hashlib
import json
import os
import re
import shutil
import sys
from pathlib import Path

VERSION_RE = re.compile(r"^\d+\.\d+\.\d+$")
TIME_RE = re.compile(r"^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$")
FILE_KEYS = ("platform", "arch", "name", "url", "size", "sha256")


def fail(msg):
    print(f"make-latest: ERROR: {msg}", file=sys.stderr)
    raise SystemExit(1)


def vkey(v):
    return tuple(int(x) for x in v.split("."))


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def load_release(vdir):
    version = vdir.name
    try:
        rel = json.loads((vdir / "release.json").read_text())
    except (OSError, ValueError) as e:
        fail(f"{vdir}/release.json unreadable: {e}")
    if not isinstance(rel, dict) or rel.get("version") != version:
        fail(f"{vdir}/release.json: version does not match the directory")
    if rel.get("product") != "TinyEditor":
        fail(f"{vdir}/release.json: product must be TinyEditor")
    if not TIME_RE.match(str(rel.get("released_at", ""))):
        fail(f"{vdir}/release.json: released_at must be UTC like 2026-12-16T12:00:00Z")
    if not re.fullmatch(r"[0-9a-f]{40}", str(rel.get("commit", ""))):
        fail(f"{vdir}/release.json: commit must be 40 hex characters")
    if not re.fullmatch(r"\d+(\.\d+){0,2}", str(rel.get("min_macos", ""))):
        fail(f"{vdir}/release.json: min_macos missing or malformed")
    files = rel.get("files")
    if not isinstance(files, list) or not files:
        fail(f"{vdir}/release.json: files must be a non-empty list")
    for f in files:
        if not isinstance(f, dict) or any(k not in f for k in FILE_KEYS):
            fail(f"{vdir}/release.json: a file entry lacks one of {FILE_KEYS}")
        if f["url"] != f"/download/files/{version}/{f['name']}":
            fail(f"{vdir}/release.json: url of {f['name']} must be /download/files/{version}/{f['name']}")
        p = vdir / f["name"]
        if not p.is_file():
            fail(f"{p} is missing")
        if p.stat().st_size != f["size"]:
            fail(f"{p}: size {p.stat().st_size} differs from release.json {f['size']}")
        if sha256(p) != f["sha256"]:
            fail(f"{p}: SHA-256 differs from release.json")
    return rel


def build(files_dir: Path, keep: int):
    vdirs = [d for d in files_dir.iterdir() if d.is_dir() and VERSION_RE.match(d.name)]
    if not vdirs:
        fail(f"no release directories in {files_dir}")
    vdirs.sort(key=lambda d: vkey(d.name), reverse=True)
    kept, dropped = vdirs[:keep], vdirs[keep:]
    rels = [load_release(d) for d in kept]
    top = rels[0]
    latest = {
        "product": "TinyEditor",
        "version": top["version"],
        "released_at": top["released_at"],
        "commit": top["commit"],
        "min_macos": top["min_macos"],
        "files": top["files"],
        "previous": [{"version": r["version"], "released_at": r["released_at"], "files": r["files"]} for r in rels[1:]],
    }
    return latest, dropped


def write_atomic(path: Path, data: dict):
    tmp = path.with_name(f".{path.name}.tmp{os.getpid()}")
    tmp.write_text(json.dumps(data, indent=2) + "\n")
    os.chmod(tmp, 0o644)
    os.replace(tmp, path)


def main(argv):
    if not argv or argv[0].startswith("-"):
        fail("usage: make-latest.py <files_dir> [--keep N]")
    files_dir = Path(argv[0])
    keep = 3
    if "--keep" in argv:
        keep = int(argv[argv.index("--keep") + 1])
    if keep < 1:
        fail("--keep must be at least 1")
    latest, dropped = build(files_dir, keep)
    write_atomic(files_dir / "latest.json", latest)
    for d in dropped:
        shutil.rmtree(d)
        print(f"pruned {d.name}")
    print(f"latest.json: {latest['version']} (+{len(latest['previous'])} previous)")


if __name__ == "__main__":
    main(sys.argv[1:])
