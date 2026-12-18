# TinyEditor

A small, native Markdown editor written in Rust with [egui](https://github.com/emilk/egui).
One binary, no web view, no JavaScript.

## Features

- **Split view** – editor on the left, live Markdown preview on the right. The
  preview can be hidden.
- **Outline** – click a heading in the preview to fold or unfold its section; a
  table of contents slides in from the side and jumps to any heading.
- **Tabs** – open several files at once. The open tabs and the active one are
  restored on the next launch.
- **Tab groups** – drag tabs to reorder them. Right-click a tab to put it into a
  named, coloured group; click the group label to collapse or expand it, drag
  the label to move the whole group, right-click it to rename, recolour, ungroup
  or close it. Groups are restored on the next launch.
- **File list** – a tree rooted at a configurable home folder, with collapsible
  folders and a filter box. By default it lists only Markdown and text files
  (`.md`, `.markdown`, `.txt`); a setting switches it to every file and folder.
- **Fonts** – pick any installed system font and size, separately for the editor
  and the preview.
- **Light and dark** – follows the system appearance by default; Settings and the
  View menu can pin it to light or dark.
- **Find** – Cmd+F searches the document, highlights every match and steps
  through them with Enter, Cmd+G and Cmd+Shift+G.
- **Menu bar** – File, Edit, View and Window menus in the macOS system menu bar; on other
  platforms File and View menus inside the window. Every item has a keyboard
  shortcut.
- **App icon** – pixel art, in a light and a dark variant; the Dock shows the one
  matching the theme while the app runs. Drawn by `assets/icon/make_icon.py`.
- **Copy on select** – selecting text in the editor copies it to the clipboard.
  On by default; can be turned off in Settings.
- **UTF-8** – files are read and written as UTF-8. A byte-order mark and Windows
  line endings are preserved on save. Files in other encodings are not opened.
- **Unsaved changes** – asks before closing a modified tab or quitting.
- **Changes on disk** – open files are watched, so edits made elsewhere (another
  program, or another computer via iCloud Drive or Dropbox) show up within a few
  seconds. If the tab has unsaved edits, a bar offers to reload or keep your
  version, and saving never silently overwrites the newer file.

## Build and run

Requires a recent stable Rust toolchain (edition 2024).

```sh
cargo run --release              # start with the last session
cargo run --release -- notes.md  # open a file
cargo test                       # run the tests
```

## Install on macOS

```sh
./install.sh
```

Builds a release binary, wraps it in `TinyEditor.app` (`scripts/bundle-mac.sh`, which
writes `dist/TinyEditor.app`), signs it and copies it to `/Applications` (or
`~/Applications` if that is not writable).

The bundle is signed ad hoc by default, which is enough to run it on the machine
that built it. To run it on other Macs it needs a Developer ID signature and
notarization; the script signs with a real identity when one is given, but does
not notarize:

```sh
CODESIGN_IDENTITY="Developer ID Application: Name (TEAMID)" ./install.sh
INSTALL_DIR="$HOME/Applications" ./install.sh
```

### Default app for Markdown and text files

After installing, select a `.md` file in Finder, press Cmd+I, pick TinyEditor
under "Open with" and click "Change All…". Repeat with a `.txt` file. From then
on double-clicking such a file opens it in a TinyEditor tab.

## Website and releases

The project site is <https://editor.tinyapplication.com/> (source in `www/`): features,
downloads of released builds, the changelog and the privacy notice. Releases are built and
published by hand on a Mac with `scripts/release-mac.sh`; how the site is built, tested,
deployed and how a release is published is described in [www/README.md](www/README.md).
The changelog is kept as one file per day in `docs/tinyeditor/changelog/`.

## Keyboard shortcuts

| Shortcut | Action |
|---|---|
| Cmd+N | New tab |
| Cmd+O | Open files |
| Cmd+S | Save |
| Cmd+Shift+S | Save As |
| Cmd+W | Close tab |
| Ctrl+Tab / Ctrl+Shift+Tab | Next / previous tab |
| Cmd+Shift+] / Cmd+Shift+[ | Next / previous tab |
| Ctrl+Shift+Up / Ctrl+Shift+Down | Bigger / smaller editor text |
| Cmd+F | Find in the document |
| Cmd+G / Cmd+Shift+G | Next / previous match (Enter in the search field also goes to the next) |
| Esc | Close the search bar |
| Cmd+B | Toggle file list |
| Cmd+P | Toggle preview |
| Cmd+T | Toggle table of contents |
| Cmd+, | Settings |
| Cmd+Q | Quit |

On Windows and Linux, Cmd is Ctrl.

On macOS, Ctrl+Shift+Up and Ctrl+Shift+Down are taken by Mission Control and
Application Windows while those shortcuts are enabled in System Settings →
Keyboard → Keyboard Shortcuts → Mission Control. Turn them off there, or use
View → Bigger / Smaller Editor Text.

## Settings

Settings, the open tabs and the collapsed folders are stored as JSON:

| Platform | Location |
|---|---|
| macOS | `~/Library/Application Support/tiny-editor/settings.json` |
| Linux | `~/.config/tiny-editor/settings.json` |
| Windows | `%APPDATA%\tiny-editor\settings.json` |

Set `TINY_EDITOR_CONFIG` to use a different file.

## Limitations

- Only macOS has been run and tested. The code has no macOS-only parts besides
  `install.sh` and the quit handling, but other platforms are untried.
- Finder, Launchpad and the Dock of an app that is not running always show the
  light icon; the dark one only appears while the app runs in the dark theme.
- The Edit menu only has the find commands. Cut, Copy and Paste are not listed:
  as menu items their Cmd+C/V/X key equivalents would be swallowed before
  reaching the editor. The shortcuts themselves work.
- Find searches the editor text of the active tab only; there is no replace and
  no search in the preview.
- With copy on select enabled you cannot select text and then paste over it: the
  selection replaces what was on the clipboard. Preview text is not auto-copied.
- "Close Group" leaves tabs with unsaved changes open instead of asking about
  each of them.
- Untitled tabs that were never saved are not restored after a restart, and
  neither is which preview sections were collapsed.
- Headings in the preview are drawn as plain text: bold, code or links inside a
  heading lose their formatting.
- The file list goes four folder levels deep and stops after 3000 entries.
- Only the regular face of a chosen font is loaded, so bold and italic in the
  preview may not use true bold and italic faces.
- Very large files (hundreds of kilobytes and up) make the editor sluggish.

## License

MIT, see [LICENSE](LICENSE). Copyright (c) 2026 Webb & Flow Ltd.
