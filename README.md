# TinyEditor

A small, native Markdown editor written in Rust with [egui](https://github.com/emilk/egui).
One binary, no web view, no JavaScript.

## Features

- **Split view** – editor on the left, live Markdown preview on the right. The
  preview can be hidden.
- **Tabs** – open several files at once. The open tabs and the active one are
  restored on the next launch.
- **File list** – a tree rooted at a configurable home folder, with collapsible
  folders and a filter box. By default it lists only Markdown and text files
  (`.md`, `.markdown`, `.txt`); a setting switches it to every file and folder.
- **Fonts** – pick any installed system font and size, separately for the editor
  and the preview.
- **Light and dark** – follows the system appearance and switches live.
- **UTF-8** – files are read and written as UTF-8. A byte-order mark and Windows
  line endings are preserved on save. Files in other encodings are not opened.
- **Unsaved changes** – asks before closing a modified tab or quitting.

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

Builds a release binary, wraps it in `TinyEditor.app`, signs it and copies it to
`/Applications` (or `~/Applications` if that is not writable).

The bundle is signed ad hoc by default, which is enough to run it on the machine
that built it. To run it on other Macs it needs a Developer ID signature and
notarization; the script signs with a real identity when one is given, but does
not notarize:

```sh
CODESIGN_IDENTITY="Developer ID Application: Name (TEAMID)" ./install.sh
INSTALL_DIR="$HOME/Applications" ./install.sh
```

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
| Cmd+B | Toggle file list |
| Cmd+P | Toggle preview |
| Cmd+, | Settings |
| Cmd+Q | Quit |

On Windows and Linux, Cmd is Ctrl.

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
- The default macOS menu bar is disabled so that Cmd+Q goes through the
  unsaved-changes prompt.
- Opening a file from Finder (double-click, "Open With") is not supported; pass
  the path as an argument or open it from inside the app.
- Untitled tabs that were never saved are not restored after a restart.
- The file list goes four folder levels deep and stops after 3000 entries.
- Only the regular face of a chosen font is loaded, so bold and italic in the
  preview may not use true bold and italic faces.
- Very large files (hundreds of kilobytes and up) make the editor sluggish.
