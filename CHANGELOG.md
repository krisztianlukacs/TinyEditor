# Changelog

Notable changes to TinyEditor, newest first. There are no tagged releases yet;
entries are grouped by the day they landed.

## 2026-12-16

### Added

- Find in the document: Cmd+F opens a search bar above the editor (searching for
  the selected text, if any). All matches are highlighted, the current one more
  strongly, with an "n of N" counter. Enter or Cmd+G goes to the next match,
  Cmd+Shift+G to the previous one, Esc closes the bar and leaves the match
  selected. Case is ignored unless "Aa" is switched on.
- An Edit menu in the menu bar with Find…, Find Next and Find Previous.
- Tab groups: right-click a tab and choose "Add to New Group" or "Move to …" to
  put tabs into a named, coloured group. Clicking the group label collapses or
  expands the group; a collapsed group still shows the tab being edited.
  Right-click the label to rename or recolour the group, ungroup it or close its
  tabs. Groups are restored on the next launch.
- Tabs can be reordered by dragging. Dropping a tab between the tabs of a group
  or onto a group label adds it to that group; dragging a group label moves the
  whole group.

## 2026-12-14

### Added

- TinyEditor can be chosen in Finder for Markdown and plain text files: "Open
  With", double-click once it is the default app, and dropping a file on the Dock
  icon all open the file in a tab. `install.sh` registers the app for `.md`,
  `.markdown` and `.txt`.

### Fixed

- Opening a file from Finder failed with "TinyEditor cannot open files in the
  Markdown format".

## 2026-12-12

### Added

- Collapsible sections in the preview: click a heading to fold or unfold the text
  below it, including its sub-sections. Collapse All and Expand All sit in the
  preview header.
- Table of contents: a panel that slides in from the right edge of the preview
  (Cmd+T, the Contents button, or View → Table of Contents). Clicking an entry
  scrolls the preview to that heading and unfolds it.

### Fixed

- Close buttons, the file list's refresh button and the copy button on code
  blocks were drawn as empty boxes because the symbol fonts were missing.

## 2026-12-09

### Added

- Bigger and smaller editor text from the keyboard: Ctrl+Shift+Up and
  Ctrl+Shift+Down, also under View → Bigger / Smaller Editor Text. On macOS the
  key combination only reaches the app once the Mission Control shortcuts using
  it are turned off in System Settings.

## 2026-12-04

### Added

- Files that change on disk are picked up automatically. Open files are checked
  every 2 seconds and when the window regains focus. An unedited tab reloads; a
  tab with unsaved edits shows a bar to reload or keep your version, and Save
  refuses to overwrite a newer file until one is chosen.

## 2026-11-30

First version.

### Added

- Split view with a live Markdown preview that can be hidden.
- Tabs for several open files; the open tabs and the active one are restored on
  the next launch.
- File list rooted at a configurable home folder, with collapsible folders
  (state remembered), a filter box, and a setting to list every file and folder
  instead of only Markdown and text files.
- System font and size selection, separately for the editor and the preview.
- Light and dark theme: follows the system by default, can be pinned in Settings
  or the View menu.
- Menu bar: File, View and Window menus in the macOS system menu bar; File and
  View menus inside the window on other platforms.
- Copy on select in the editor, on by default, switchable in Settings.
- Prompt for unsaved changes when closing a modified tab or quitting.
- UTF-8 only reading and writing; byte-order mark and Windows line endings are
  preserved on save.
- `install.sh`, which builds a signed `TinyEditor.app` into Applications.
