#!/usr/bin/env python3
"""Assemble the static site: www/src (layout, pages, partials, static) plus the
changelog in docs/tinyeditor/changelog/ -> www/site/. Standard library only.

    python3 www/tools/build.py [--config <json>] [--out <dir>]

The output in www/site/ is committed and never edited by hand. The build fails
loudly (non-zero exit, message on stderr) if a changelog file does not have the
exact shape this converter understands. Set SOURCE_DATE_EPOCH for a
reproducible build time.
"""
import datetime as dt
import html
import json
import os
import re
import shutil
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
REPO = ROOT.parent
SRC = ROOT / "src"
OUT = ROOT / "site"
CHANGELOG_DIR = REPO / "docs" / "tinyeditor" / "changelog"
BASE = "https://editor.tinyapplication.com"

NAV = [
    ("download", "/download/", "Download"),
    ("changelog", "/changelog/", "Changelog"),
    ("support", "/support/", "Support"),
    ("privacy", "/privacy/", "Privacy"),
]
DEFAULT_CONFIG = SRC / "site.json"
SAFE_ID = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_.-]{0,99}$")
SUPPORT_KEYS = {"form_id", "iframe_id", "privacy_url"}
NEWSLETTER_KEYS = {"action", "project", "list", "ping_src"}
NEWSLETTER_URLS = ("action", "ping_src")
HOSTNAME = re.compile(r"^(?=.{1,253}$)([A-Za-z0-9]([A-Za-z0-9-]{0,61}[A-Za-z0-9])?\.)+[A-Za-z]{2,63}$")
DIGITS = re.compile(r"^[0-9]+$")


def die(msg: str) -> "NoReturn":  # noqa: F821
    print(f"build.py: ERROR: {msg}", file=sys.stderr)
    raise SystemExit(1)


def now_utc() -> dt.datetime:
    epoch = os.environ.get("SOURCE_DATE_EPOCH")
    if epoch:
        return dt.datetime.fromtimestamp(int(epoch), dt.timezone.utc)
    return dt.datetime.now(dt.timezone.utc).replace(microsecond=0)


def app_version() -> str:
    text = (REPO / "Cargo.toml").read_text()
    m = re.search(r'^version\s*=\s*"(\d+\.\d+\.\d+)"', text, re.M)
    if not m:
        die("no version found in Cargo.toml")
    return m.group(1)


# ---------------------------------------------------------------- changelog

LINK_RE = re.compile(r"\[([^\]\n]+)\]\(([^)\s]+)\)")
CODE_RE = re.compile(r"`([^`\n]+)`")
BOLD_RE = re.compile(r"\*\*([^*\n]+)\*\*")
ENTRY_RE = re.compile(r"^## \[(\d\d):(\d\d) UTC\] (\S.*)$")
SUB_RE = re.compile(r"^### (\S.*)$")


def inline(text: str, where: str) -> str:
    """Escape, then convert code spans, links and bold. Anything left over that
    looks like Markdown this converter does not support is an error."""
    stash = []

    def keep_code(m):
        stash.append(f"<code>{html.escape(m.group(1), quote=False)}</code>")
        return f"\x00{len(stash) - 1}\x00"

    text = CODE_RE.sub(keep_code, text)
    text = html.escape(text, quote=False)

    def link(m):
        url = html.unescape(m.group(2))
        if not re.match(r"^(https?://|/|#)", url):
            die(f"{where}: unsupported link target {url!r}")
        return f'<a href="{html.escape(url, quote=True)}">{m.group(1)}</a>'

    text = LINK_RE.sub(link, text)
    text = BOLD_RE.sub(r"<strong>\1</strong>", text)
    if "`" in text or "*" in text:
        die(f"{where}: unsupported inline Markdown (stray ` or *): {text[:80]!r}")
    return re.sub(r"\x00(\d+)\x00", lambda m: stash[int(m.group(1))], text)


def parse_day(path: Path) -> dict:
    date = path.stem
    if not re.fullmatch(r"\d{4}-\d\d-\d\d", date):
        die(f"{path.name}: file name must be YYYY-MM-DD.md")
    lines = path.read_text().split("\n")
    if lines and lines[-1] == "":
        lines.pop()
    if not lines or lines[0] != f"# {date}":
        die(f"{path.name}: first line must be '# {date}'")
    entries = []
    entry = None
    block = None  # ("p", [lines]) | ("ul", [[lines]...])

    def close_block():
        nonlocal block
        if block is not None:
            if entry is None:
                die(f"{path.name}: content before the first '## [HH:MM UTC]' entry")
            entry["blocks"].append(block)
            block = None

    for n, line in enumerate(lines[1:], start=2):
        where = f"{path.name}:{n}"
        if "\t" in line:
            die(f"{where}: tab character")
        if line.strip() == "":
            if block and block[0] == "p":
                close_block()
            continue  # a blank line inside a list does not end it
        m = ENTRY_RE.match(line)
        if m:
            close_block()
            hh, mm = int(m.group(1)), int(m.group(2))
            if hh > 23 or mm > 59:
                die(f"{where}: invalid time")
            entry = {"time": f"{m.group(1)}:{m.group(2)}", "title": m.group(3), "blocks": []}
            entries.append(entry)
            continue
        m = SUB_RE.match(line)
        if m:
            close_block()
            if entry is None:
                die(f"{where}: '###' before the first entry")
            entry["blocks"].append(("h", m.group(1)))
            continue
        if line.startswith("#"):
            die(f"{where}: unsupported heading: {line!r}")
        if re.match(r"^(\s*\d+[.)]\s|\s*>|\s*```|\s*\||\s*[*+]\s|\s{4,}\S)", line):
            die(f"{where}: unsupported Markdown construct: {line!r}")
        if line.startswith("- "):
            if block is None or block[0] != "ul":
                close_block()
                block = ("ul", [])
            block[1].append([line[2:]])
            continue
        if line.startswith("  ") and block and block[0] == "ul" and not line.startswith("   "):
            block[1][-1].append(line[2:])
            continue
        if line.startswith(" "):
            die(f"{where}: unexpected indentation: {line!r}")
        if block is None or block[0] != "p":
            close_block()
            block = ("p", [])
        block[1].append(line)
    close_block()
    if not entries:
        die(f"{path.name}: no '## [HH:MM UTC] title' entry")
    times = [e["time"] for e in entries]
    if times != sorted(times, reverse=True):
        die(f"{path.name}: entries must be ordered newest first (times {times})")
    for e in entries:
        if not e["blocks"]:
            die(f"{path.name}: entry '{e['title']}' is empty")
    return {"date": date, "entries": entries}


def render_blocks(blocks, where: str) -> str:
    out = []
    for kind, val in blocks:
        if kind == "h":
            out.append(f"<h4>{inline(val, where)}</h4>")
        elif kind == "p":
            out.append(f"<p>{inline(' '.join(val), where)}</p>")
        else:
            items = "".join(f"<li>{inline(' '.join(i), where)}</li>" for i in val)
            out.append(f"<ul>{items}</ul>")
    return "\n".join(out)


def load_changelog():
    files = sorted((p for p in CHANGELOG_DIR.glob("*.md") if p.name != "index.md"), reverse=True)
    if not files:
        die(f"no changelog files in {CHANGELOG_DIR}")
    days = [parse_day(p) for p in files]
    # the index must list every day, one short row each
    index = (CHANGELOG_DIR / "index.md").read_text() if (CHANGELOG_DIR / "index.md").exists() else die("changelog index.md missing")
    rows = {m.group(1): m.group(0) for m in re.finditer(r"^\|\s*\[(\d{4}-\d\d-\d\d)\]\(\1\.md\)\s*\|.*\|\s*$", index, re.M)}
    for d in days:
        row = rows.get(d["date"])
        if row is None:
            die(f"index.md has no row for {d['date']}")
        if len(row) > 420:
            die(f"index.md row for {d['date']} is {len(row)} characters (keep it near 300)")
    return days


def changelog_html(days) -> str:
    parts = []
    for d in days:
        where = f"{d['date']}.md"
        parts.append(f'<section class="cl-day" id="{d["date"]}">')
        parts.append(f'<h2><a href="#{d["date"]}">{d["date"]}</a><small>UTC</small></h2>')
        for e in d["entries"]:
            parts.append('<article class="cl-entry">')
            parts.append(f'<h3><span class="cl-time">{e["time"]} UTC</span>{inline(e["title"], where)}</h3>')
            parts.append(render_blocks(e["blocks"], where))
            parts.append("</article>")
        parts.append("</section>")
    return "\n".join(parts)


def feed_xml(days, built: dt.datetime) -> str:
    def stamp(day, time):
        return f"{day}T{time}:00Z"

    updated = stamp(days[0]["date"], days[0]["entries"][0]["time"])
    items = []
    for d in days:
        where = f"{d['date']}.md"
        body = "\n".join(
            f"<h3>{inline(e['title'], where)} ({e['time']} UTC)</h3>\n{render_blocks(e['blocks'], where)}" for e in d["entries"]
        )
        body = re.sub(r'href="/', f'href="{BASE}/', body)
        items.append(
            "  <entry>\n"
            f"    <id>tag:editor.tinyapplication.com,{d['date']}:changelog</id>\n"
            f"    <title>TinyEditor changelog {d['date']}</title>\n"
            f"    <updated>{stamp(d['date'], d['entries'][0]['time'])}</updated>\n"
            f'    <link rel="alternate" type="text/html" href="{BASE}/changelog/#{d["date"]}"/>\n'
            f'    <content type="html">{html.escape(body)}</content>\n'
            "  </entry>\n"
        )
    return (
        '<?xml version="1.0" encoding="utf-8"?>\n'
        '<feed xmlns="http://www.w3.org/2005/Atom">\n'
        "  <id>tag:editor.tinyapplication.com,2026:changelog</id>\n"
        "  <title>TinyEditor changelog</title>\n"
        f"  <updated>{updated}</updated>\n"
        f'  <link rel="self" type="application/atom+xml" href="{BASE}/changelog/feed.xml"/>\n'
        f'  <link rel="alternate" type="text/html" href="{BASE}/changelog/"/>\n'
        "  <author><name>Webb &amp; Flow Ltd</name></author>\n" + "".join(items) + "</feed>\n"
    )


# ------------------------------------------------------------------- config


def check_https(name: str, key: str, value) -> None:
    if not isinstance(value, str) or not re.fullmatch(r"https://[A-Za-z0-9.-]+(:\d+)?(/[^\s\"'<>]*)?", value):
        die(f"{name}.{key} must be an https URL without spaces or quotes, got {value!r}")


def load_config(path: Path) -> dict:
    """Read and strictly validate the third-party switches (see README)."""
    try:
        cfg = json.loads(path.read_text())
    except (OSError, ValueError) as e:
        die(f"{path}: cannot read config: {e}")
    if not isinstance(cfg, dict) or set(cfg) != {"support_form", "newsletter"}:
        die(f"{path}: must be an object with exactly the keys support_form and newsletter")
    sf, nl = cfg["support_form"], cfg["newsletter"]
    if sf is not None:
        if not isinstance(sf, dict) or set(sf) != SUPPORT_KEYS:
            die(f"{path}: support_form must be null or have exactly the keys {sorted(SUPPORT_KEYS)}")
        for k in ("form_id", "iframe_id"):
            if not isinstance(sf[k], str) or not SAFE_ID.match(sf[k]):
                die(f"support_form.{k} must match {SAFE_ID.pattern}, got {sf[k]!r}")
        check_https("support_form", "privacy_url", sf["privacy_url"])
    if nl is not None:
        if not isinstance(nl, dict) or set(nl) != NEWSLETTER_KEYS:
            die(f"{path}: newsletter must be null or have exactly the keys {sorted(NEWSLETTER_KEYS)}")
        if not isinstance(nl["project"], str) or not HOSTNAME.match(nl["project"]):
            die(f"newsletter.project must be a hostname, got {nl['project']!r}")
        if not isinstance(nl["list"], str) or not DIGITS.match(nl["list"]):
            die(f"newsletter.list must be a numeric id (digits only) as a string, got {nl['list']!r}")
        for k in NEWSLETTER_URLS:
            check_https("newsletter", k, nl[k])
    return cfg


# -------------------------------------------------------------------- pages

CONFIG: dict = {"support_form": None, "newsletter": None}


def flags() -> dict:
    sf, nl = CONFIG["support_form"], CONFIG["newsletter"]
    return {"support_form": sf is not None, "newsletter": nl is not None, "forms": sf is not None or nl is not None}


def render(text: str) -> str:
    """Partials, then {{#if flag}}..{{/if}} / {{#unless flag}}..{{/unless}}
    (not nested), then {{support_form.key}} / {{newsletter.key}} values."""
    text = re.sub(r"\{\{> (\w+)\}\}", lambda m: (SRC / "partials" / f"{m.group(1)}.html").read_text(), text)
    fl = flags()

    def cond(m):
        if m.group(2) not in fl:
            die(f"unknown flag {m.group(2)!r} in a template")
        return m.group(3) if fl[m.group(2)] == (m.group(1) == "if") else ""

    text = re.sub(r"\{\{#(if|unless) (\w+)\}\}(.*?)\{\{/\1\}\}", cond, text, flags=re.S)

    def val(m):
        block = CONFIG[m.group(1)]
        if block is None or m.group(2) not in block:
            die(f"{{{{{m.group(1)}.{m.group(2)}}}}} used while the switch is off or the key is unknown")
        return html.escape(block[m.group(2)], quote=True)

    return re.sub(r"\{\{(support_form|newsletter)\.(\w+)\}\}", val, text)


def parse(path: Path):
    head, sep, body = path.read_text().partition("\n---\n")
    if not sep:
        die(f"{path.name}: missing '---' header separator")
    meta = {}
    for line in head.splitlines():
        k, _, v = line.partition(":")
        meta[k.strip()] = v.strip()
    for key in ("title", "description", "path"):
        if key not in meta:
            die(f"{path.name}: header lacks '{key}'")
    return meta, body


def main():
    global CONFIG, OUT
    args = sys.argv[1:]
    config_path = DEFAULT_CONFIG
    while args:
        flag = args.pop(0)
        if flag in ("--config", "--out") and args:
            value = Path(args.pop(0)).resolve()
            if flag == "--config":
                config_path = value
            else:
                OUT = value
        else:
            die("usage: build.py [--config <json>] [--out <dir>]")
    CONFIG = load_config(config_path)
    built = now_utc()
    version = app_version()
    days = load_changelog()

    keep = None
    files_dir = OUT / "download" / "files"
    if files_dir.exists():  # release files live here on a dev machine; never wipe them
        keep = OUT.parent / ".site-download-files.keep"
        if keep.exists():
            shutil.rmtree(keep)
        files_dir.rename(keep)
    if OUT.exists():
        shutil.rmtree(OUT)
    shutil.copytree(SRC / "static", OUT)
    if keep is not None:
        (OUT / "download").mkdir(parents=True, exist_ok=True)
        keep.rename(OUT / "download" / "files")

    layout = (SRC / "layout.html").read_text()
    sitemap = []
    for page in sorted((SRC / "pages").glob("*.html")):
        meta, body = parse(page)
        if meta.get("requires") and not flags().get(meta["requires"]):
            continue  # page exists only while its switch is on
        path = meta["path"]
        nav = "".join(
            f'<a href="{href}"' + (' aria-current="page"' if meta.get("nav") == key else "") + f">{label}</a>"
            for key, href, label in NAV
        )
        scripts = "".join(f'<script src="/assets/{n.strip()}" defer></script>\n' for n in meta.get("script", "").split(",") if n.strip())
        robots = '<meta name="robots" content="noindex">\n' if meta.get("noindex") == "yes" else ""
        head_extra = meta["head_extra"] + "\n" if meta.get("head_extra") else ""
        title = meta["title"] if meta["title"].startswith("TinyEditor") else meta["title"] + " | TinyEditor"
        content = render(body)
        if "{{changelog}}" in content:
            content = content.replace("{{changelog}}", changelog_html(days))
        out_html = layout
        for k, v in {
            "{{title}}": title,
            "{{description}}": meta["description"],
            "{{canonical}}": f"{BASE}/{path}",
            "{{robots}}": robots,
            "{{head_extra}}": head_extra,
            "{{nav}}": nav,
            "{{scripts}}": scripts,
            "{{version}}": version,
            "{{year}}": str(built.year),
            "{{content}}": content,
        }.items():
            out_html = out_html.replace(k, v)
        left = re.findall(r"\{\{[^}]*\}\}", out_html)
        if left:
            die(f"{page.name}: unresolved placeholders {left}")
        if path.endswith(".html"):
            target = OUT / path
        else:
            target = OUT / path / "index.html"
            target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(out_html)
        if meta.get("sitemap", "yes") == "yes":
            sitemap.append(f"{BASE}/{path}")

    (OUT / "changelog" / "feed.xml").write_text(feed_xml(days, built))
    (OUT / "sitemap.xml").write_text(
        '<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n'
        + "".join(f"  <url><loc>{u}</loc></url>\n" for u in sitemap)
        + "</urlset>\n"
    )
    (OUT / "health.json").write_text(
        json.dumps({"status": "ok", "version": version, "built_at": built.strftime("%Y-%m-%dT%H:%M:%SZ")}) + "\n"
    )
    print(f"switches: support_form={'on' if CONFIG['support_form'] else 'off'}, newsletter={'on' if CONFIG['newsletter'] else 'off'}")
    print(f"built {len(sitemap)} indexed pages, {len(days)} changelog days, version {version} into {OUT}")


if __name__ == "__main__":
    main()
