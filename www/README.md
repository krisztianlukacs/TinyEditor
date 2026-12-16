# TinyEditor website (editor.tinyapplication.com)

Static site: no framework, no CDN, no web fonts, no analytics, no cookies, system font
stack. Vanilla JavaScript only for the Light / Dark / Auto switch and the download page.

## Layout

| Path | What |
|---|---|
| `src/pages/*.html` | Page bodies with a small header (`title`, `description`, `path`, `nav`, optional `script`, `head_extra`, `noindex`, `sitemap`) |
| `src/layout.html` | Shared head, header, footer (version from `Cargo.toml`) |
| `src/partials/` | Snippets, included with `{{> name}}` |
| `src/static/` | CSS, JS, icons, `robots.txt`, copied as is |
| `src/site.json` | Build-time switches for the third-party integrations (see below) |
| `tools/build.py` | Assembles `site/` (standard library only); `--config <json> --out <dir>` for test builds |
| `site/` | Generated output, **committed**. Never edit by hand |
| `tools/devserver.py`, `serve.sh` | Local preview |
| `tests/check_site.py` | Playwright end-to-end check |
| `deploy/` | Scripts that run on the web host (`setup-site.sh`, `publish-release.sh`, `make-latest.py`, nginx provisioning) and their test |

The changelog page (`/changelog/`) and `/changelog/feed.xml` are generated at build time
from `docs/tinyeditor/changelog/YYYY-MM-DD.md`. The converter understands exactly what
those files use (headings, paragraphs, bullet lists with wrapped lines, inline code, bold,
links) and the build fails loudly on anything else, or if `index.md` lacks a row for a day.
`health.json` is `{"status","version","built_at"}` for uptime monitoring.

After any change in `src/`, the changelog files or the version in `Cargo.toml`:

    python3 www/tools/build.py

then commit `src/` and `site/` together. `SOURCE_DATE_EPOCH` makes the build time reproducible.

## Third-party switches (`src/site.json`)

`{"support_form": null, "newsletter": null}` is the committed state: the support page says the form is coming soon, no newsletter block or thanks page exists, and the privacy page has no sections for them. Each key switches one integration on at build time; the build fails loudly on any other shape.

    "support_form": {"form_id": "...", "iframe_id": "bou-support", "privacy_url": "https://..."}
    "newsletter":   {"action": "https://app.forwardhub.com/subscribe", "project": "tinyapplication.com",
                     "list": "123", "ping_src": "https://app.forwardhub.com/subscribe/ping"}

Exactly these keys, URLs must be https; `form_id`/`iframe_id` match `[A-Za-z0-9][A-Za-z0-9_.-]*`; newsletter `project` is a hostname and `list` is a numeric id as a string (digits only). The newsletter form posts only `email`: project, list and `language=en` go in the action query string, there are no hidden fields (the provider stores every other POST field as personal data; the redirect to `/newsletter/thanks/` is a list setting on the provider side). The 1x1 ping image and the provider's `Referer` requirement mean the site must never send `Referrer-Policy: no-referrer`. With `support_form` set, `/support/` embeds the BestOfUsers iframe and `/privacy/` gains a "Support form" section. With `newsletter` set, the sign-up block (partial `newsletter.html`) appears on the home, download and support pages, `/newsletter/thanks/` is built, and `/privacy/` gains a "Newsletter" section. Templates use `{{#if support_form}}`, `{{#if newsletter}}`, `{{#if forms}}` (either) and `{{#unless ...}}` blocks (not nested) and `{{support_form.key}}` / `{{newsletter.key}}` values; a page header `requires: newsletter` builds the page only when that switch is on. After changing `site.json`, rebuild and commit `src/` and `site/` together.

## Preview and test

    ./www/serve.sh 8080              # foreground; stop with Ctrl+C

    cd www
    uv venv && uv pip install -r requirements-test.txt    # once
    python3 tools/build.py && .venv/bin/python tests/check_site.py

The check starts its own server on a free port, tests every page in light and dark, at
desktop and mobile width (no console errors, no horizontal overflow), the download page
with no `latest.json`, a valid mocked one and invalid ones, the changelog and the theme
switch, and every combination of the third-party switches (the real build with both off, plus a temporary build from `tests/switches-on.json` with both on; external hosts are blocked by route interception), and writes screenshots to `tests/screenshots/` (gitignored). If Playwright's
browser download does not match, point `TE_CHROMIUM` at an installed Chromium or
headless-shell binary.

    python3 www/deploy/test_publish.py   # publish-release.sh and latest.json logic, temp dirs only

## `latest.json`

`/download/files/latest.json` drives the download page and the home page button:

```json
{"product":"TinyEditor","version":"0.1.0","released_at":"2026-12-16T12:00:00Z","commit":"<40 hex>",
 "min_macos":"11.0",
 "files":[{"platform":"macos","arch":"arm64","name":"TinyEditor-0.1.0-macos-arm64.dmg",
           "url":"/download/files/0.1.0/TinyEditor-0.1.0-macos-arm64.dmg","size":1234,"sha256":"<64 hex>"}],
 "previous":[{"version":"...","released_at":"...","files":[ "...same shape..." ]}]}
```

The page validates the shape strictly (product, `x.y.z` version, UTC timestamp, 40-hex
commit, file `url` must be a path under `/download/files/`, `sha256` 64 hex, `previous`
present) and treats anything else, a 404 or a network error as "no release has been
published yet". `previous` may be empty. Each release directory also keeps its own
`release.json` (the same shape without `previous`); `deploy/make-latest.py` builds
`latest.json` from them.

## One-time setup

On the web host, as the deploy user (not root, with sudo rights). DNS first: an A record
for `editor.tinyapplication.com` pointing at that host.

    sudo install -d -o "$USER" -g "$(id -gn)" /opt/editor.tinyapplication.com
    curl -fsSLo /tmp/setup-site.sh https://raw.githubusercontent.com/krisztianlukacs/TinyEditor/main/www/deploy/setup-site.sh
    bash /tmp/setup-site.sh

`setup-site.sh` makes a sparse clone (only `www/site` and `www/deploy`) over https, creates
`www/site/download/files/` and `<checkout>/incoming/` (outside `www/site`, never served),
checks the DNS name resolves to one of this host's own IPv4 addresses (exit 4 with a clear
message if not), runs `provision-nginx-vhost.sh --static-root` (nginx + Let's Encrypt) and
polls `https://editor.tinyapplication.com/health.json` for up to 15 seconds. Re-running it
is a `git pull` plus the same verification.

On the Mac, once: `cp scripts/release.local.env.example scripts/release.local.env` and set
`TE_PUBLISH_HOST` (ssh target of the deploy user, `user@your-server`) and, if different,
`TE_SITE_DIR`. The file is gitignored; no real host name belongs in the repository.

## Updating the site

    python3 www/tools/build.py        # then commit src/ and site/, push
    # on the host:
    cd /opt/editor.tinyapplication.com && git pull --ff-only

nginx serves the files straight from the checkout; nothing else to restart. The release
files under `www/site/download/files/` are gitignored, so a pull never touches them.

## Publishing a release (owner, by hand, on the Mac, never automatic)

1. Bump the version in `Cargo.toml`, update the changelog, commit, push to `main`.
2. Test the app on your Mac.
3. `scripts/release-mac.sh` (use `--dry-run` first to stop before the upload;
   `--first-release` for the very first one). It refuses unless you are on `main`, clean and
   equal to `origin/main`, and refuses a version that is already published. It then runs
   `cargo test --release`, `scripts/bundle-mac.sh`, builds
   `dist/TinyEditor-<ver>-macos-<arch>.dmg`, writes `dist/release/<ver>/` (dmg, `SHA256SUMS`,
   `release.json`), uploads it by scp to `<site>/incoming/<ver>/`, runs
   `www/deploy/publish-release.sh <ver>` on the host and finally checks over https that
   `latest.json` shows the new version and the dmg answers 200 with the right size. The whole
   output is kept in `dist/release-logs/`.
4. `cargo clean` afterwards (disk space).

`publish-release.sh` verifies the checksums, refuses an already published version, moves the
files to `download/files/<ver>/`, writes `latest.json` atomically as the last step, keeps the
newest three versions and prints a `RESULT:` line (non-zero exit on any failure).

The app is signed ad hoc unless `CODESIGN_IDENTITY` is set, and is not notarized, which is why
the download page explains "Open Anyway". Notarization would remove that step.
