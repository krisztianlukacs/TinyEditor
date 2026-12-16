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
import shutil
import socket
import subprocess
import sys
import tempfile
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
PAGES = ["/", "/download/", "/changelog/", "/support/", "/privacy/"]
ON_CONFIG = WWW / "tests" / "switches-on.json"
EXTERNAL_HOSTS = ("form.bestofusers.com", "app.forwardhub.com")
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
    tmp = tempfile.mkdtemp(prefix="te-site-switches-")
    extra = []
    try:
        # Both switch states are built into temp dirs, so the test does not depend on
        # what www/src/site.json currently enables (the committed site is tested as is).
        off_config = Path(tmp) / "off.json"
        off_config.write_text('{"support_form": null, "newsletter": null}\n')
        bases = {}
        for name, config in (("off", off_config), ("on", ON_CONFIG)):
            subprocess.run([sys.executable, str(WWW / "tools" / "build.py"), "--config", str(config), "--out", f"{tmp}/{name}"], check=True, capture_output=True)
            p = free_port()
            s = devserver.make_server(p, Path(tmp) / name)
            threading.Thread(target=s.serve_forever, daemon=True).start()
            extra.append(s)
            bases[name] = f"http://127.0.0.1:{p}"
        run(base, version, days, bases["off"], bases["on"])
    finally:
        srv.shutdown()
        srv.server_close()
        for s in extra:
            s.shutdown()
            s.server_close()
        shutil.rmtree(tmp, ignore_errors=True)
    print(f"\n{passed} checks passed, {len(failures)} failed")
    for f in failures:
        print("  -", f)
    return 1 if failures else 0


def run(base, version, days, base_off, base_on):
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

        # 7. third-party switches: off (the real site) and on (temporary build)
        switches(browser, base_off, base_on, version)
        browser.close()


def external_stub(ctx, seen):
    """Block the third-party hosts: record the request, answer with something harmless."""
    def handler(route):
        seen.append(route.request.url)
        if route.request.resource_type == "image":
            route.fulfill(status=200, content_type="image/gif", body=bytes.fromhex("47494638396101000100800000000000ffffff21f90401000000002c00000000010001000002024401003b"))
        elif route.request.resource_type == "script":
            route.fulfill(status=200, content_type="text/javascript", body="")
        else:
            route.fulfill(status=200, content_type="text/html", body="<!doctype html><title>stub</title>")
    for h in EXTERNAL_HOSTS:
        ctx.route(f"**://{h}/**", handler)


def switches(browser, base_off, base_on, version):
    cfg = json.loads(ON_CONFIG.read_text())
    sf, nl = cfg["support_form"], cfg["newsletter"]
    withnl = ["/", "/download/", "/support/"]
    without = ["/changelog/", "/privacy/"]

    for state, base in (("off", base_off), ("on", base_on)):
        on = state == "on"
        # structure per page, plain desktop
        ctx = browser.new_context(viewport={"width": 1280, "height": 860})
        fulfil(ctx, status=404, body="x")
        seen = []
        external_stub(ctx, seen)
        page = ctx.new_page()
        errors = []
        watch(page, errors, allow_manifest_404=True)
        for path in PAGES:
            page.goto(base + path, wait_until="networkidle")
            nav = page.locator("nav.nav a").all_inner_texts()
            check(nav == ["Download", "Changelog", "Support", "Privacy"], f"[{state}] nav order {nav}")
            check(page.locator("nav.nav a[href='/support/']").count() == 1, f"[{state}] {path} nav has support link")
            has_form = page.locator("form.nl-form").count()
            want = 1 if (on and path in withnl) else 0
            check(has_form == want, f"[{state}] {path} newsletter form count {has_form} != {want}")
            if want:
                check(page.locator("h2#nl-h").inner_text() == "Release news by e-mail", f"[{state}] {path} newsletter heading")
        # sitemap and thanks page
        st_sm = urllib.request.urlopen(base + "/sitemap.xml").read().decode()
        check("/support/" in st_sm, f"[{state}] sitemap lists support")
        check("/newsletter/thanks/" not in st_sm, f"[{state}] thanks page not in sitemap")
        try:
            code = urllib.request.urlopen(base + "/newsletter/thanks/").status
        except urllib.error.HTTPError as e:
            code = e.code
        check(code == (200 if on else 404), f"[{state}] thanks page status {code}")
        if on:
            page.goto(base + "/newsletter/thanks/")
            check("Check your inbox to confirm" in page.locator("h1").inner_text(), "thanks page heading")
            check(page.locator("meta[name=robots][content=noindex]").count() == 1, "thanks page noindex")

        # support page
        page.goto(base + "/support/", wait_until="networkidle")
        body = page.locator("main").inner_text()
        for w in ("TinyEditor version", "macOS version", "Steps", "expected"):
            check(w.lower() in body.lower(), f"[{state}] support mentions {w!r}")
        gh = page.locator("main a[href='https://github.com/krisztianlukacs/TinyEditor/issues']")
        check(gh.count() == 1 and "public" in body, f"[{state}] support: GitHub issues link and public note")
        if on:
            fr = page.locator("iframe")
            check(fr.count() == 1, "support iframe present")
            fid = fr.get_attribute("id")
            src = fr.get_attribute("data-bou-src")
            check(fid == sf["iframe_id"], f"iframe id {fid}")
            check(src == f"https://form.bestofusers.com/form/{sf['form_id']}.html?lang=en&id={sf['iframe_id']}", f"iframe data-bou-src {src}")
            check(fr.get_attribute("title") == "Contact TinyEditor support", "iframe title")
            check(fr.get_attribute("data-bou-nodelay") is not None and fr.get_attribute("data-bou-noreferer") is not None, "iframe data attributes")
            check(fr.get_attribute("loading") == "lazy" and "max-width:680px" in fr.get_attribute("style"), "iframe style/lazy")
            check(page.locator("script[src='https://form.bestofusers.com/iframe.js'][async]").count() == 1, "iframe.js script")
            check(page.locator(f"main a[href='{sf['privacy_url']}']").count() >= 1 and "form.bestofusers.com" in body, "support form provider note and privacy link")
            check("coming soon" not in body, "no coming-soon text when on")
        else:
            check(page.locator("iframe").count() == 0 and page.locator("script[src*='bestofusers']").count() == 0, "no iframe/script when off")
            check("contact form is coming soon" in body, "coming-soon sentence when off")

        # newsletter form details
        if on:
            page.goto(base + "/", wait_until="networkidle")
            f = page.locator("form.nl-form")
            want_action = f"{nl['action']}?project={nl['project']}&list={nl['list']}&language=en"
            check(f.get_attribute("method") == "post" and f.get_attribute("action") == want_action, f"newsletter form method/action {f.get_attribute('action')}")
            check(f.locator("input").count() == 1 and f.locator("input[type=email][name=email][required]").count() == 1, "only the email input in the form")
            check(f.locator("input[type=hidden]").count() == 0, "no hidden inputs")
            check(f.locator("button[type=submit]").inner_text() == "Subscribe", "subscribe button")
            ping = page.locator(f"img[src='{nl['ping_src']}']")
            check(ping.count() == 1 and ping.get_attribute("width") == "1" and ping.get_attribute("alt") == "", "ping image")
            check(page.locator("section.newsletter-sec a").evaluate_all("l => l.map(a => a.getAttribute('href'))") == ["/privacy/#newsletter"], "note links only to our privacy section")
            check(page.locator("meta[name=referrer]").count() == 0, "no referrer meta")
            check(any(u == nl["ping_src"] for u in seen), "ping image was requested")
        else:
            check(not seen, f"[off] no request to third-party hosts: {seen}")

        # privacy sections
        page.goto(base + "/privacy/")
        ptxt = page.locator("main").inner_text()
        check((page.locator("h2#support-form").count() == 1) == on and ("Support form" in ptxt) == on, f"[{state}] privacy support-form section")
        check((page.locator("h2#newsletter").count() == 1) == on and ("forwardhub.com" in ptxt) == on, f"[{state}] privacy newsletter section")
        if on:
            nt = " ".join(page.locator("h2#newsletter ~ p").first.locator("xpath=..").inner_text().split())
            nt = nt[nt.index("Newsletter"):nt.index("Where the data is processed")]
            for fact in ("Webb & Flow Ltd", "forwardhub.com", "Mailchimp Transactional (Mandrill)", "IP address", "user agent", "12 months", "5 years", "without a deadline", "pseudonymised", "hashed suppression marker", "fwh_ping", "24 hours", "no personal data", "bot protection", "Art. 6(1)(a)", "unsubscribing"):
                check(fact in nt, f"privacy newsletter fact {fact!r}")
            check(page.locator(f"main a[href='{sf['privacy_url']}']").count() == 1, "privacy support provider link")
        else:
            check("There are no accounts or comments. There are no forms." in " ".join(ptxt.split()), "off: original privacy statements kept")
        check(not errors, f"[{state}] switch errors: {errors}")
        ctx.close()

        # light/dark and mobile screenshots + overflow for the affected pages
        for scheme in ("light", "dark"):
            for sname, size in {"desktop": {"width": 1280, "height": 860}, "mobile": {"width": 390, "height": 844}}.items():
                ctx = browser.new_context(color_scheme=scheme, viewport=size)
                fulfil(ctx, status=404, body="x")
                external_stub(ctx, [])
                paths = ["/support/", "/privacy/", "/"] + (["/newsletter/thanks/"] if on else [])
                for path in paths:
                    page = ctx.new_page()
                    errors = []
                    watch(page, errors, allow_manifest_404=True)
                    page.goto(base + path, wait_until="networkidle")
                    over = page.evaluate("document.documentElement.scrollWidth - document.documentElement.clientWidth")
                    check(over <= 0, f"[{state}] {path} {scheme}/{sname} overflow {over}px")
                    bg = page.evaluate("getComputedStyle(document.body).backgroundColor")
                    check(bg.startswith("rgb(21,") == (scheme == "dark"), f"[{state}] {path} theme {scheme}")
                    check(not errors, f"[{state}] {path} {scheme}/{sname} errors: {errors}")
                    name = ("home" if path == "/" else path.strip("/").replace("/", "-")) + f"-{state}-{scheme}-{sname}"
                    page.screenshot(path=str(SHOTS / f"switch-{name}.png"), full_page=True)
                    page.close()
                ctx.close()


if __name__ == "__main__":
    sys.exit(main())
