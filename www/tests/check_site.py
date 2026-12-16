#!/usr/bin/env python3
"""End-to-end check of the built site with headless Chromium.

Setup (once):  cd www && uv venv && uv pip install -r requirements-test.txt
Run:           cd www && python3 tools/build.py && .venv/bin/python tests/check_site.py
Starts the preview server on a free port and stops it at the end. The release
manifest is never read from disk here: it is mocked per case (route
interception). Screenshots go to www/tests/screenshots/ (gitignored)."""
import json
import os
import re
import socket
import sys
import threading
import urllib.request
from pathlib import Path
from urllib.parse import urldefrag, urljoin, urlparse

from playwright.sync_api import sync_playwright

WWW = Path(__file__).resolve().parent.parent
REPO = WWW.parent
sys.path.insert(0, str(WWW / "tools"))
import devserver  # noqa: E402

SHOTS = WWW / "tests" / "screenshots"
PAGES = ["/", "/download/", "/changelog/", "/privacy/"]
MANIFEST_GLOB = "**/download/files/latest.json"
SHA_A = "a" * 63 + "1"
SHA_B = "b" * 63 + "2"
COMMIT = "0123456789abcdef0123456789abcdef01234567"


def release(version, when, size=4194304, sha=SHA_A):
    return {
        "version": version,
        "released_at": when,
        "files": [{"platform": "macos", "arch": "arm64", "name": f"TinyEditor-{version}-macos-arm64.dmg",
                   "url": f"/download/files/{version}/TinyEditor-{version}-macos-arm64.dmg", "size": size, "sha256": sha}],
    }


VALID = {
    "product": "TinyEditor", "commit": COMMIT, "min_macos": "11.0",
    **release("0.2.0", "2026-12-20T09:30:00Z", 4194304, SHA_A),
    "previous": [release("0.1.0", "2026-12-16T12:00:00Z", 3145728, SHA_B)],
}


def with_(**kw):
    d = json.loads(json.dumps(VALID))
    d.update(kw)
    return d


def bad_file(**kw):
    d = json.loads(json.dumps(VALID))
    d["files"][0].update(kw)
    return d


INVALID = {
    "wrong product": with_(product="Other"),
    "bad version": with_(version="v2"),
    "bad date": with_(released_at="yesterday"),
    "bad commit": with_(commit="abc"),
    "no files": with_(files=[]),
    "previous missing": {k: v for k, v in VALID.items() if k != "previous"},
    "external url": bad_file(url="https://evil.example/x.dmg"),
    "path traversal": bad_file(url="/download/files/../secret"),
    "bad sha": bad_file(sha256="XYZ"),
    "size as string": bad_file(size="12"),
    "not an object": [1, 2, 3],
}

failures = []
passed = 0


def check(cond, msg):
    global passed
    if cond:
        passed += 1
    else:
        failures.append(msg)
        print("FAIL:", msg)


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def fulfil(ctx, status=200, payload=None, body=None):
    text = body if body is not None else json.dumps(payload)
    ctx.route(MANIFEST_GLOB, lambda r: r.fulfill(status=status, content_type="application/json", body=text))


def watch(page, errors, allow_manifest_404=False):
    def on_console(msg):
        if msg.type != "error":
            return
        if allow_manifest_404 and "404" in msg.text and "Failed to load resource" in msg.text:
            return  # the expected 404 of latest.json when nothing is published
        errors.append(f"console: {msg.text}")

    page.on("console", on_console)
    page.on("pageerror", lambda e: errors.append(f"pageerror: {e}"))


def main():
    SHOTS.mkdir(parents=True, exist_ok=True)
    devserver.Handler.log_message = lambda *a, **k: None
    port = free_port()
    srv = devserver.make_server(port)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    base = f"http://127.0.0.1:{port}"
    version = re.search(r'^version\s*=\s*"([^"]+)"', (REPO / "Cargo.toml").read_text(), re.M).group(1)
    days = sorted(p.stem for p in (REPO / "docs" / "tinyeditor" / "changelog").glob("2*.md"))
    try:
        run(base, version, days)
    finally:
        srv.shutdown()
        srv.server_close()
    print(f"\n{passed} checks passed, {len(failures)} failed")
    for f in failures:
        print("  -", f)
    return 1 if failures else 0


def run(base, version, days):
    with sync_playwright() as pw:
        exe = os.environ.get("TE_CHROMIUM")  # optional: a Chromium that is already installed
        browser = pw.chromium.launch(executable_path=exe) if exe else pw.chromium.launch()

        # 1. static files and HTTP behaviour
        def get(path):
            try:
                with urllib.request.urlopen(base + path) as r:
                    return r.status, r.read().decode()
            except urllib.error.HTTPError as e:
                return e.code, e.read().decode()

        st, body = get("/health.json")
        h = json.loads(body)
        check(st == 200 and h["status"] == "ok" and h["version"] == version and re.fullmatch(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ", h["built_at"]), f"health.json shape: {body}")
        check(get("/robots.txt")[0] == 200, "robots.txt")
        st, sm = get("/sitemap.xml")
        check(st == 200 and "/download/" in sm and "404" not in sm, "sitemap.xml")
        check(get("/no/such/page/")[0] == 404, "unknown path gives 404")
        st, feed = get("/changelog/feed.xml")
        check(st == 200 and feed.count("<entry>") == len(days), f"feed has one entry per day ({feed.count('<entry>')} vs {len(days)})")
        check("tag:editor.tinyapplication.com" in feed, "feed ids")

        # 2. every page, light and dark, desktop and mobile
        sizes = {"desktop": {"width": 1280, "height": 860}, "mobile": {"width": 390, "height": 844}}
        for scheme in ("light", "dark"):
            for sname, size in sizes.items():
                ctx = browser.new_context(color_scheme=scheme, viewport=size)
                fulfil(ctx, status=404, body="not found")
                for path in PAGES + ["/does-not-exist/"]:
                    page = ctx.new_page()
                    errors = []
                    watch(page, errors, allow_manifest_404=True)
                    resp = page.goto(base + path, wait_until="networkidle")
                    want = 404 if path == "/does-not-exist/" else 200
                    check(resp.status == want, f"{path} status {resp.status} != {want}")
                    check(page.locator("h1").count() == 1, f"{path} has exactly one h1")
                    check(f"TinyEditor {version}" in page.locator("footer").inner_text(), f"{path} footer shows the version")
                    foot = page.locator("footer").inner_text()
                    check("Webb & Flow Ltd" in foot and "GitHub" in foot and "Changelog" in foot and "Privacy" in foot, f"{path} footer links/owner")
                    over = page.evaluate("document.documentElement.scrollWidth - document.documentElement.clientWidth")
                    check(over <= 0, f"{path} {scheme}/{sname}: horizontal overflow {over}px")
                    bg = page.evaluate("getComputedStyle(document.body).backgroundColor")
                    dark_bg = bg.startswith("rgb(21,") or bg.startswith("rgb(21, ")
                    check(dark_bg == (scheme == "dark"), f"{path} theme follows system {scheme}: bg {bg}")
                    check(not errors, f"{path} {scheme}/{sname} errors: {errors}")
                    name = ("home" if path == "/" else path.strip("/").replace("/", "-")) + f"-{scheme}-{sname}"
                    page.screenshot(path=str(SHOTS / f"{name}.png"), full_page=True)
                    page.close()
                ctx.close()

        # 3. internal links all resolve
        ctx = browser.new_context()
        fulfil(ctx, status=404, body="x")
        page = ctx.new_page()
        seen = set()
        for path in PAGES:
            page.goto(base + path)
            for href in page.eval_on_selector_all("a[href]", "els => els.map(e => e.getAttribute('href'))"):
                url = urldefrag(urljoin(base + path, href))[0]
                if urlparse(url).netloc == urlparse(base).netloc and url not in seen:
                    seen.add(url)
                    st = get(urlparse(url).path)[0]
                    check(st == 200, f"link {href} on {path} -> {st}")
            for a in page.eval_on_selector_all("a[href^='http']", "els => els.map(e => e.href)"):
                pass
        ctx.close()

        # 4. download page, three cases
        ctx = browser.new_context(viewport={"width": 1100, "height": 900})
        fulfil(ctx, status=404, body="nf")
        page = ctx.new_page()
        errors = []
        watch(page, errors, allow_manifest_404=True)
        page.goto(base + "/download/", wait_until="networkidle")
        st_text = page.locator("#dl-status").inner_text()
        check("No release has been published yet" in st_text, f"no release text: {st_text}")
        check(page.locator("#dl-release").is_hidden(), "release card hidden without latest.json")
        check(page.locator("#first-open").is_hidden(), "first-open notice hidden without a release")
        check(page.locator("#source").is_visible() and "./install.sh" in page.locator("#source").inner_text(), "build-from-source instructions visible")
        check(not errors, f"no-release errors: {errors}")
        ctx.close()

        ctx = browser.new_context(viewport={"width": 1100, "height": 900})
        fulfil(ctx, payload=VALID)
        page = ctx.new_page()
        errors = []
        watch(page, errors)
        page.goto(base + "/download/", wait_until="networkidle")
        card = page.locator("#dl-release")
        check(card.is_visible(), "release card visible with valid latest.json")
        txt = card.inner_text()
        check("0.2.0" in txt and "2026-12-20 09:30 UTC" in txt, f"version and UTC date: {txt!r}")
        check(SHA_A in txt and "TinyEditor-0.2.0-macos-arm64.dmg" in txt and "4.0 MB" in txt, "file name, size, sha256")
        check("macOS 11 or later" in txt and "Apple Silicon" in txt, f"requirements: {txt!r}")
        href = card.locator("a.btn").get_attribute("href")
        check(href == "/download/files/0.2.0/TinyEditor-0.2.0-macos-arm64.dmg", f"download href {href}")
        check(page.locator("#first-open").is_visible() and "Open Anyway" in page.locator("#first-open").inner_text(), "first-open: Open Anyway")
        check("xattr -dr com.apple.quarantine /Applications/TinyEditor.app" in page.locator("#first-open").inner_text(), "first-open: xattr command")
        prev = page.locator("#previous")
        check(prev.is_visible() and "0.1.0" in prev.inner_text() and "TinyEditor-0.1.0-macos-arm64.dmg" in prev.inner_text(), "previous releases listed")
        page.screenshot(path=str(SHOTS / "download-release-light-desktop.png"), full_page=True)
        page.emulate_media(color_scheme="dark")
        page.screenshot(path=str(SHOTS / "download-release-dark-desktop.png"), full_page=True)
        check(not errors, f"valid-release errors: {errors}")
        # home button shows the version
        page.goto(base + "/", wait_until="networkidle")
        check("0.2.0" in page.locator("[data-dl-version]").inner_text(), "home download button shows the version")
        ctx.close()

        for label, payload in INVALID.items():
            ctx = browser.new_context()
            fulfil(ctx, payload=payload)
            page = ctx.new_page()
            errors = []
            watch(page, errors)
            page.goto(base + "/download/", wait_until="networkidle")
            check("No release has been published yet" in page.locator("#dl-status").inner_text() and page.locator("#dl-release").is_hidden(), f"invalid manifest ({label}) treated as no release")
            check(not errors, f"invalid manifest ({label}) errors: {errors}")
            ctx.close()
        ctx = browser.new_context()
        fulfil(ctx, body="{not json")
        page = ctx.new_page()
        page.goto(base + "/download/", wait_until="networkidle")
        check("No release has been published yet" in page.locator("#dl-status").inner_text(), "invalid JSON treated as no release")
        ctx.close()

        # 5. changelog lists every day
        ctx = browser.new_context()
        fulfil(ctx, status=404, body="x")
        page = ctx.new_page()
        page.goto(base + "/changelog/")
        ids = page.eval_on_selector_all("section.cl-day", "els => els.map(e => e.id)")
        check(ids == sorted(days, reverse=True), f"changelog days {ids} vs files {sorted(days, reverse=True)}")
        text = page.locator("#changelog").inner_text()
        check("Tab groups" in text and "UTC" in text and "`" not in text and "**" not in text, "changelog rendered without raw Markdown")
        check(page.locator("#changelog li").count() > 10, "changelog has list items")
        check(page.locator("link[rel=alternate][type='application/atom+xml']").count() == 1, "changelog advertises the feed")
        page.goto(base + f"/changelog/#{days[0]}")
        ctx.close()

        # 6. theme switch: Light / Dark / Auto, persisted, Auto follows the system live
        ctx = browser.new_context(color_scheme="light")
        fulfil(ctx, status=404, body="x")
        page = ctx.new_page()
        page.goto(base + "/")

        def theme():
            return page.evaluate("document.documentElement.getAttribute('data-theme')")

        def bg():
            return page.evaluate("getComputedStyle(document.body).backgroundColor")

        check(theme() is None and page.locator(".theme-switch [data-mode=auto]").get_attribute("aria-pressed") == "true", "starts on Auto")
        page.click(".theme-switch [data-mode=dark]")
        check(theme() == "dark" and bg().startswith("rgb(21"), "Dark applies")
        page.goto(base + "/privacy/")
        check(theme() == "dark" and page.locator(".theme-switch [data-mode=dark]").get_attribute("aria-pressed") == "true", "Dark persists across pages")
        page.reload()
        check(theme() == "dark", "Dark persists across reload")
        page.click(".theme-switch [data-mode=light]")
        page.emulate_media(color_scheme="dark")
        check(theme() == "light" and not bg().startswith("rgb(21"), "explicit Light ignores a system change")
        page.click(".theme-switch [data-mode=auto]")
        check(theme() is None and bg().startswith("rgb(21"), "Auto follows the system (now dark)")
        page.emulate_media(color_scheme="light")
        check(not bg().startswith("rgb(21"), "Auto follows the system live (back to light)")
        page.reload()
        check(theme() is None, "Auto persists across reload")
        ctx.close()
        browser.close()


if __name__ == "__main__":
    sys.exit(main())
