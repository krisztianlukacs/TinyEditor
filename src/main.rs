#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use eframe::egui::{
    self, FontData, FontDefinitions, FontFamily, FontId, Key, KeyboardShortcut, Modifiers,
    TextStyle,
};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use serde::{Deserialize, Serialize};

const EDITOR_FAMILY: &str = "editor";
const PREVIEW_FAMILY: &str = "preview";
const EXTENSIONS: [&str; 3] = ["md", "markdown", "txt"];
const MAX_TREE_DEPTH: usize = 4;
const MAX_TREE_ENTRIES: usize = 3000;
const MIN_EDITOR_WIDTH: f32 = 260.0;
/// Smallest and largest selectable font size, in points.
const FONT_SIZE_RANGE: (f32, f32) = (8.0, 48.0);
/// How often open files are checked for changes made by other programs or by sync
/// (e.g. iCloud Drive bringing in an edit from another computer).
const DISK_POLL: Duration = Duration::from_secs(2);

// ------------------------------------------------------------------- settings

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Default)]
#[serde(rename_all = "lowercase")]
enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

impl Theme {
    const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];

    fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }

    #[cfg(target_os = "macos")]
    fn menu_id(self) -> &'static str {
        match self {
            Self::System => "theme-system",
            Self::Light => "theme-light",
            Self::Dark => "theme-dark",
        }
    }

    fn preference(self) -> egui::ThemePreference {
        match self {
            Self::System => egui::ThemePreference::System,
            Self::Light => egui::ThemePreference::Light,
            Self::Dark => egui::ThemePreference::Dark,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
struct Settings {
    theme: Theme,
    home_dir: Option<PathBuf>,
    editor_font: Option<String>,
    editor_size: f32,
    preview_font: Option<String>,
    preview_size: f32,
    show_preview: bool,
    /// Table of contents panel inside the preview.
    show_toc: bool,
    show_files: bool,
    /// List every file and folder instead of only markdown/text files.
    show_all_files: bool,
    /// Copy the editor selection to the clipboard as soon as it is made.
    copy_on_select: bool,
    /// Folders the user has collapsed in the file list.
    collapsed_dirs: BTreeSet<PathBuf>,
    /// Files open in tabs, restored on the next launch.
    open_files: Vec<PathBuf>,
    active_file: Option<PathBuf>,
    /// Tab groups and the files in them.
    tab_groups: Vec<SavedGroup>,
}

/// A tab group as stored between launches.
#[derive(Serialize, Deserialize, Clone, PartialEq, Default)]
#[serde(default)]
struct SavedGroup {
    name: String,
    color: usize,
    collapsed: bool,
    files: Vec<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            home_dir: None,
            editor_font: None,
            editor_size: 15.0,
            preview_font: None,
            preview_size: 15.0,
            show_preview: true,
            show_toc: false,
            show_files: true,
            show_all_files: false,
            copy_on_select: true,
            collapsed_dirs: BTreeSet::new(),
            open_files: Vec::new(),
            active_file: None,
            tab_groups: Vec::new(),
        }
    }
}

impl Settings {
    fn path() -> Option<PathBuf> {
        if let Some(p) = std::env::var_os("TINY_EDITOR_CONFIG") {
            return Some(PathBuf::from(p));
        }
        dirs::config_dir().map(|d| d.join("tiny-editor").join("settings.json"))
    }

    fn load() -> Self {
        Self::path()
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    fn save(&self) -> Result<(), String> {
        let path = Self::path().ok_or("no config directory")?;
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(path, json).map_err(|e| e.to_string())
    }
}

// ---------------------------------------------------------------------- fonts

struct SystemFonts {
    db: fontdb::Database,
    families: Vec<String>,
}

impl SystemFonts {
    fn load() -> Self {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        let families: BTreeSet<String> = db
            .faces()
            .filter_map(|f| f.families.first().map(|(name, _)| name.clone()))
            .filter(|name| !name.starts_with('.'))
            .collect();
        Self {
            db,
            families: families.into_iter().collect(),
        }
    }

    /// File contents of the family's regular (non-bold, non-italic) face.
    fn data(&self, family: &str) -> Option<FontData> {
        let id = self.db.query(&fontdb::Query {
            families: &[fontdb::Family::Name(family)],
            ..Default::default()
        })?;
        self.db.with_face_data(id, |bytes, index| {
            FontData::from_blob(Arc::new(bytes.to_vec()), index)
        })
    }
}

/// Always defines the `editor` and `preview` families; the chosen system font
/// goes first, with egui's built-in fonts kept behind it as fallbacks.
fn apply_fonts(ctx: &egui::Context, settings: &Settings, sys: Option<&SystemFonts>) {
    let mut defs = FontDefinitions::default();
    let slots = [
        (EDITOR_FAMILY, &settings.editor_font, FontFamily::Monospace),
        (
            PREVIEW_FAMILY,
            &settings.preview_font,
            FontFamily::Proportional,
        ),
    ];
    for (slot, chosen, base) in slots {
        let mut list = defs.families.get(&base).cloned().unwrap_or_default();
        if let (Some(name), Some(sys)) = (chosen, sys) {
            if let Some(data) = sys.data(name) {
                let key = format!("user-{slot}");
                defs.font_data.insert(key.clone(), Arc::new(data));
                list.insert(0, key);
            }
        }
        defs.families.insert(FontFamily::Name(slot.into()), list);
    }
    ctx.set_fonts(defs);
}

// ------------------------------------------------------------------- document

/// What the file on disk looked like when it was last read or written.
#[derive(Clone, Copy, PartialEq)]
struct DiskState {
    modified: Option<SystemTime>,
    len: u64,
    /// Hash of the raw bytes, so a touched-but-unchanged file is not a change.
    hash: u64,
}

impl DiskState {
    fn new(meta: &fs::Metadata, bytes: &[u8]) -> Self {
        let mut hasher = DefaultHasher::new();
        bytes.hash(&mut hasher);
        Self {
            modified: meta.modified().ok(),
            len: meta.len(),
            hash: hasher.finish(),
        }
    }

    /// `true` if the metadata suggests the file may have changed since.
    fn stale(&self, meta: &fs::Metadata) -> bool {
        meta.modified().ok() != self.modified || meta.len() != self.len
    }
}

#[derive(Default)]
struct Document {
    /// Unique per tab; keeps cursor, undo and scroll state separate.
    id: u64,
    path: Option<PathBuf>,
    text: String,
    dirty: bool,
    bom: bool,
    crlf: bool,
    /// Last known state of the file on disk; `None` for unsaved documents.
    disk: Option<DiskState>,
    /// The file changed on disk while this tab had unsaved edits.
    conflict: bool,
    /// Keys of the sections collapsed in the preview (see `Section::key`).
    collapsed: HashSet<String>,
    /// Id of the tab group this tab belongs to.
    group: Option<u64>,
}

// ----------------------------------------------------------------- tab groups

/// A named, coloured run of neighbouring tabs that can be collapsed.
struct TabGroup {
    id: u64,
    name: String,
    /// Index into `GROUP_COLORS`.
    color: usize,
    collapsed: bool,
}

const GROUP_COLORS: [(&str, egui::Color32); 8] = [
    ("Grey", egui::Color32::from_rgb(95, 99, 104)),
    ("Blue", egui::Color32::from_rgb(26, 115, 232)),
    ("Red", egui::Color32::from_rgb(217, 48, 37)),
    ("Orange", egui::Color32::from_rgb(209, 110, 0)),
    ("Green", egui::Color32::from_rgb(24, 128, 56)),
    ("Pink", egui::Color32::from_rgb(208, 24, 132)),
    ("Purple", egui::Color32::from_rgb(132, 48, 206)),
    ("Teal", egui::Color32::from_rgb(0, 123, 131)),
];

/// What is being dragged along the tab bar.
#[derive(Clone, Copy, PartialEq)]
enum TabDrag {
    Tab(u64),
    Group(u64),
}

/// Makes the tabs of every group neighbours again: a tab that sits apart from
/// its group moves to the end of it.
fn regroup(docs: &mut Vec<Document>) {
    let mut ordered: Vec<Document> = Vec::with_capacity(docs.len());
    for doc in docs.drain(..) {
        let last = doc
            .group
            .and_then(|group| ordered.iter().rposition(|d| d.group == Some(group)));
        match last {
            Some(last) => ordered.insert(last + 1, doc),
            None => ordered.push(doc),
        }
    }
    *docs = ordered;
}

/// Moves the tab at `from` so that it ends up in front of the tab now at `to`
/// (`to == docs.len()` moves it to the end). Dropped between two tabs of a group it
/// joins that group; dropped at the edge of its own group it stays in it; anywhere
/// else it leaves its group.
fn move_tab(docs: &mut Vec<Document>, from: usize, to: usize) {
    let mut doc = docs.remove(from);
    let to = if to > from { to - 1 } else { to }.min(docs.len());
    let left = to.checked_sub(1).and_then(|i| docs[i].group);
    let right = docs.get(to).and_then(|d| d.group);
    doc.group = if left.is_some() && left == right {
        left
    } else if doc.group.is_some() && (doc.group == left || doc.group == right) {
        doc.group
    } else {
        None
    };
    docs.insert(to, doc);
}

/// Moves all tabs of `group` in front of the tab now at `to`, never into the
/// middle of another group.
fn move_group(docs: &mut Vec<Document>, group: u64, to: usize) {
    let Some(start) = docs.iter().position(|d| d.group == Some(group)) else {
        return;
    };
    let len = docs[start..]
        .iter()
        .take_while(|d| d.group == Some(group))
        .count();
    let mut to = to.min(docs.len());
    if (start..=start + len).contains(&to) {
        return;
    }
    // Inside another group: go in front of that group instead.
    while to > 0
        && to < docs.len()
        && docs[to].group.is_some()
        && docs[to - 1].group == docs[to].group
    {
        to -= 1;
    }
    let moved: Vec<Document> = docs.drain(start..start + len).collect();
    let to = if to > start { to - len } else { to };
    docs.splice(to..to, moved);
}

impl Document {
    fn load(path: &Path) -> Result<Self, String> {
        // Metadata first: if the file changes while it is read, the next check sees
        // a newer timestamp and compares contents instead of missing the change.
        let meta = fs::metadata(path).map_err(|e| format!("Cannot read: {e}"))?;
        let bytes = fs::read(path).map_err(|e| format!("Cannot read: {e}"))?;
        let disk = DiskState::new(&meta, &bytes);
        let (bom, bytes) = match bytes.strip_prefix(b"\xEF\xBB\xBF") {
            Some(rest) => (true, rest.to_vec()),
            None => (false, bytes),
        };
        let text = String::from_utf8(bytes)
            .map_err(|_| "Not valid UTF-8, file was not opened.".to_owned())?;
        let crlf = text.contains("\r\n");
        Ok(Self {
            id: 0,
            path: Some(path.to_owned()),
            text: if crlf {
                text.replace("\r\n", "\n")
            } else {
                text
            },
            dirty: false,
            bom,
            crlf,
            disk: Some(disk),
            conflict: false,
            group: None,
            collapsed: HashSet::new(),
        })
    }

    fn write(&mut self, path: &Path) -> Result<(), String> {
        let mut out = String::with_capacity(self.text.len() + 3);
        if self.bom {
            out.push('\u{FEFF}');
        }
        if self.crlf {
            out.push_str(&self.text.replace('\n', "\r\n"));
        } else {
            out.push_str(&self.text);
        }
        fs::write(path, &out).map_err(|e| format!("Cannot save: {e}"))?;
        self.disk = fs::metadata(path)
            .ok()
            .map(|meta| DiskState::new(&meta, out.as_bytes()));
        self.path = Some(path.to_owned());
        self.dirty = false;
        self.conflict = false;
        Ok(())
    }

    fn name(&self) -> String {
        self.path
            .as_deref()
            .and_then(Path::file_name)
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "untitled.md".to_owned())
    }
}

// -------------------------------------------------------------------- outline

/// One heading of a document together with the text below it, up to the next heading.
struct Section {
    /// 1 to 6; 0 for the text before the first heading.
    level: u8,
    title: String,
    /// Identifies the section while the document is edited: level, title and which
    /// occurrence of that pair it is. Used to remember what is collapsed.
    key: String,
    /// Byte range of the text below the heading, the heading itself excluded.
    body: std::ops::Range<usize>,
}

struct Outline {
    /// In document order; the first is always the level-0 text before any heading.
    sections: Vec<Section>,
    /// Every `[label]: url` definition of the document. Sections are rendered one by
    /// one, so each gets these appended to keep reference-style links working.
    link_defs: String,
}

/// Splits a document at its top-level headings. Headings nested in quotes or lists
/// and `#` lines inside code blocks do not start a section.
fn outline(text: &str) -> Outline {
    use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

    let options = Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_DEFINITION_LIST;
    let parser = Parser::new_ext(text, options);

    let mut def_spans: Vec<std::ops::Range<usize>> = parser
        .reference_definitions()
        .iter()
        .map(|(_, def)| def.span.clone())
        .collect();
    def_spans.sort_by_key(|span| span.start);
    let link_defs: String = def_spans
        .into_iter()
        .map(|span| format!("{}\n", text[span].trim_end()))
        .collect();

    let mut sections = vec![Section {
        level: 0,
        title: String::new(),
        key: String::new(),
        body: 0..0,
    }];
    let mut occurrences: HashMap<(u8, String), usize> = HashMap::new();
    let mut depth = 0usize;
    // Level, title so far and end offset of the top-level heading being read.
    let mut heading: Option<(u8, String, usize)> = None;

    for (event, range) in parser.into_offset_iter() {
        match event {
            Event::Start(Tag::Heading { level, .. }) if depth == 0 => {
                if let Some(previous) = sections.last_mut() {
                    previous.body.end = range.start;
                }
                heading = Some((level as u8, String::new(), range.end));
                depth += 1;
            }
            Event::End(TagEnd::Heading(_)) if depth == 1 && heading.is_some() => {
                depth -= 1;
                if let Some((level, title, end)) = heading.take() {
                    let title = title.trim().to_owned();
                    let nth = occurrences.entry((level, title.clone())).or_insert(0);
                    *nth += 1;
                    sections.push(Section {
                        level,
                        key: format!("{level}:{title}#{nth}"),
                        title,
                        body: end..end,
                    });
                }
            }
            Event::Start(_) => depth += 1,
            Event::End(_) => depth = depth.saturating_sub(1),
            Event::Text(part) | Event::Code(part) => {
                if let Some((_, title, _)) = &mut heading {
                    title.push_str(&part);
                }
            }
            _ => {}
        }
    }
    if let Some(last) = sections.last_mut() {
        last.body.end = text.len();
    }
    Outline {
        sections,
        link_defs,
    }
}

// ------------------------------------------------------------------ file list

struct Entry {
    path: PathBuf,
    name: String,
    depth: usize,
    is_dir: bool,
}

/// Recursively collects the file list. With `all` every visible file and folder is
/// listed. Otherwise only markdown/text files are, and folders without any are skipped
/// to keep unrelated directories out, except empty ones: a freshly created folder
/// must show up so it can be seen (and saved into).
fn scan(dir: &Path, depth: usize, all: bool, budget: &mut usize) -> Vec<Entry> {
    let Ok(read) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut items: Vec<(bool, String, PathBuf)> = read
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                return None;
            }
            let path = e.path();
            let is_dir = path.is_dir();
            let wanted = all
                || is_dir
                || path
                    .extension()
                    .and_then(|x| x.to_str())
                    .is_some_and(|x| EXTENSIONS.contains(&x.to_ascii_lowercase().as_str()));
            wanted.then_some((is_dir, name, path))
        })
        .collect();
    items.sort_by_key(|(is_dir, name, _)| (!*is_dir, name.to_lowercase()));

    let mut out = Vec::new();
    for (is_dir, name, path) in items {
        if *budget == 0 {
            break;
        }
        if is_dir {
            if depth + 1 >= MAX_TREE_DEPTH {
                continue;
            }
            let children = scan(&path, depth + 1, all, budget);
            if all || !children.is_empty() || is_empty_dir(&path) {
                *budget = budget.saturating_sub(1);
                out.push(Entry {
                    path,
                    name,
                    depth,
                    is_dir,
                });
                out.extend(children);
            }
        } else {
            *budget -= 1;
            out.push(Entry {
                path,
                name,
                depth,
                is_dir,
            });
        }
    }
    out
}

/// `true` if the folder has no visible (non-hidden) entries.
fn is_empty_dir(dir: &Path) -> bool {
    fs::read_dir(dir).is_ok_and(|read| {
        !read
            .flatten()
            .any(|e| !e.file_name().to_string_lossy().starts_with('.'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outline_splits_at_top_level_headings_only() {
        let text = "\
intro

# One

text [a link][ref]

```
# not a heading
```

## Sub

> # quoted heading

Setext
======

# One

[ref]: https://example.com
";
        let outline = outline(text);
        let summary: Vec<(u8, &str, &str)> = outline
            .sections
            .iter()
            .map(|s| (s.level, s.title.as_str(), s.key.as_str()))
            .collect();
        assert_eq!(
            summary,
            [
                (0, "", ""),
                (1, "One", "1:One#1"),
                (2, "Sub", "2:Sub#1"),
                (1, "Setext", "1:Setext#1"),
                (1, "One", "1:One#2"),
            ]
        );
        let body = |i: usize| &text[outline.sections[i].body.clone()];
        assert_eq!(body(0).trim(), "intro");
        assert!(body(1).contains("# not a heading"));
        assert!(body(2).contains("quoted heading"));
        assert_eq!(body(3).trim(), "");
        assert_eq!(outline.link_defs, "[ref]: https://example.com\n");
    }

    #[test]
    fn find_matches_respects_case_and_multibyte_text() {
        let text = "Árvíz, ÁRVÍZ and árvíz; İstanbul aaa";
        let found = |query, case| -> Vec<&str> {
            find_matches(text, query, case)
                .into_iter()
                .map(|range| &text[range])
                .collect()
        };
        assert_eq!(found("árvíz", false), ["Árvíz", "ÁRVÍZ", "árvíz"]);
        assert_eq!(found("árvíz", true), ["árvíz"]);
        assert_eq!(found("stanbul", false), ["stanbul"]);
        assert_eq!(found("aa", false), ["aa"]);
        assert!(found("", false).is_empty());
        assert!(found("missing", false).is_empty());
    }

    /// Tabs as "id" or "id:group", in order.
    fn tabs(spec: &str) -> Vec<Document> {
        spec.split_whitespace()
            .map(|tab| {
                let (id, group) = tab.split_once(':').unwrap_or((tab, ""));
                Document {
                    id: id.parse().unwrap(),
                    group: group.parse().ok(),
                    ..Document::default()
                }
            })
            .collect()
    }

    fn shown(docs: &[Document]) -> String {
        let tab = |d: &Document| match d.group {
            Some(group) => format!("{}:{group}", d.id),
            None => d.id.to_string(),
        };
        docs.iter().map(tab).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn tabs_move_and_join_or_leave_groups() {
        let moved = |spec: &str, from, to| {
            let mut docs = tabs(spec);
            move_tab(&mut docs, from, to);
            shown(&docs)
        };
        // plain reordering, forwards, backwards and to the end
        assert_eq!(moved("1 2 3 4", 0, 2), "2 1 3 4");
        assert_eq!(moved("1 2 3 4", 3, 0), "4 1 2 3");
        assert_eq!(moved("1 2 3 4", 0, 4), "2 3 4 1");
        // dropped between two tabs of a group: joins it
        assert_eq!(moved("1 2:7 3:7 4", 0, 2), "2:7 1:7 3:7 4");
        // reordered inside its group, also to the group's edge: stays
        assert_eq!(moved("1 2:7 3:7 4", 2, 1), "1 3:7 2:7 4");
        assert_eq!(moved("1 2:7 3:7 4", 1, 3), "1 3:7 2:7 4");
        // dropped away from its group: leaves it
        assert_eq!(moved("1 2:7 3:7 4", 1, 0), "2 1 3:7 4");
        assert_eq!(moved("1 2:7 3:7 4", 2, 4), "1 2:7 4 3");
    }

    #[test]
    fn groups_move_as_a_whole_and_stay_together() {
        let moved = |spec: &str, group, to| {
            let mut docs = tabs(spec);
            move_group(&mut docs, group, to);
            shown(&docs)
        };
        assert_eq!(moved("1 2:7 3:7 4 5", 7, 0), "2:7 3:7 1 4 5");
        assert_eq!(moved("1 2:7 3:7 4 5", 7, 5), "1 4 5 2:7 3:7");
        assert_eq!(moved("1 2:7 3:7 4 5", 7, 2), "1 2:7 3:7 4 5");
        // never into the middle of another group
        assert_eq!(moved("1:8 2:8 3:8 4:7 5", 7, 1), "4:7 1:8 2:8 3:8 5");

        let mut docs = tabs("1:7 2 3:7 4:8 5 6:8");
        regroup(&mut docs);
        assert_eq!(shown(&docs), "1:7 3:7 2 4:8 6:8 5");
    }

    #[test]
    fn scan_lists_empty_folders_but_not_unrelated_ones() {
        let root = std::env::temp_dir().join(format!("tiny-editor-scan-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("new-empty")).unwrap();
        fs::create_dir_all(root.join("notes")).unwrap();
        fs::create_dir_all(root.join("photos")).unwrap();
        fs::write(root.join("notes/a.md"), "x").unwrap();
        fs::write(root.join("photos/b.png"), "x").unwrap();

        let names = |all| -> Vec<String> {
            scan(&root, 0, all, &mut 100)
                .into_iter()
                .map(|e| e.name)
                .collect()
        };
        let (filtered, everything) = (names(false), names(true));
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(filtered, ["new-empty", "notes", "a.md"]);
        assert_eq!(
            everything,
            ["new-empty", "notes", "a.md", "photos", "b.png"]
        );
    }

    #[test]
    fn disk_state_tells_edits_from_touches() {
        let path = std::env::temp_dir().join(format!("tiny-editor-disk-{}.md", std::process::id()));
        fs::write(&path, "one").unwrap();
        let mut doc = Document::load(&path).unwrap();
        let known = doc.disk.unwrap();

        // Same bytes rewritten (as sync services do): content hash is unchanged.
        std::thread::sleep(Duration::from_millis(20));
        fs::write(&path, "one").unwrap();
        assert_eq!(
            Document::load(&path).unwrap().disk.unwrap().hash,
            known.hash
        );

        // A real edit from elsewhere: metadata and hash both change.
        fs::write(&path, "one two").unwrap();
        assert!(known.stale(&fs::metadata(&path).unwrap()));
        assert_ne!(
            Document::load(&path).unwrap().disk.unwrap().hash,
            known.hash
        );

        // Our own save records what is on disk, so it is not seen as a change.
        doc.text = "mine".to_owned();
        doc.write(&path).unwrap();
        let saved = doc.disk.unwrap();
        fs::remove_file(&path).ok();
        assert!(!doc.conflict);
        assert_eq!(saved.len, 4);
    }
}

// ------------------------------------------------------------------------ app

/// Everything reachable from both the menu bar and the keyboard.
#[derive(Clone, Copy)]
enum Command {
    New,
    Open,
    Save,
    SaveAs,
    CloseTab,
    NextTab,
    PrevTab,
    Find,
    FindNext,
    FindPrev,
    ToggleFiles,
    TogglePreview,
    ToggleToc,
    FontBigger,
    FontSmaller,
    Settings,
    Quit,
}

impl Command {
    /// Checked in this order, so Shift variants come before their plain counterparts.
    const ALL: [Self; 17] = [
        Self::SaveAs,
        Self::Save,
        Self::Open,
        Self::New,
        Self::CloseTab,
        Self::PrevTab,
        Self::NextTab,
        Self::Find,
        Self::FindPrev,
        Self::FindNext,
        Self::ToggleFiles,
        Self::TogglePreview,
        Self::ToggleToc,
        Self::FontBigger,
        Self::FontSmaller,
        Self::Settings,
        Self::Quit,
    ];

    #[cfg(target_os = "macos")]
    fn menu_id(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Open => "open",
            Self::Save => "save",
            Self::SaveAs => "save-as",
            Self::CloseTab => "close-tab",
            Self::NextTab => "next-tab",
            Self::PrevTab => "prev-tab",
            Self::Find => "find",
            Self::FindNext => "find-next",
            Self::FindPrev => "find-prev",
            Self::ToggleFiles => "toggle-files",
            Self::TogglePreview => "toggle-preview",
            Self::ToggleToc => "toggle-toc",
            Self::FontBigger => "font-bigger",
            Self::FontSmaller => "font-smaller",
            Self::Settings => "settings",
            Self::Quit => "quit",
        }
    }

    fn shortcut(self) -> KeyboardShortcut {
        let (modifiers, key) = match self {
            Self::New => (Modifiers::COMMAND, Key::N),
            Self::Open => (Modifiers::COMMAND, Key::O),
            Self::Save => (Modifiers::COMMAND, Key::S),
            Self::SaveAs => (Modifiers::COMMAND | Modifiers::SHIFT, Key::S),
            Self::CloseTab => (Modifiers::COMMAND, Key::W),
            Self::NextTab => (Modifiers::CTRL, Key::Tab),
            Self::PrevTab => (Modifiers::CTRL | Modifiers::SHIFT, Key::Tab),
            Self::Find => (Modifiers::COMMAND, Key::F),
            Self::FindNext => (Modifiers::COMMAND, Key::G),
            Self::FindPrev => (Modifiers::COMMAND | Modifiers::SHIFT, Key::G),
            Self::ToggleFiles => (Modifiers::COMMAND, Key::B),
            Self::TogglePreview => (Modifiers::COMMAND, Key::P),
            Self::ToggleToc => (Modifiers::COMMAND, Key::T),
            Self::FontBigger => (Modifiers::CTRL | Modifiers::SHIFT, Key::ArrowUp),
            Self::FontSmaller => (Modifiers::CTRL | Modifiers::SHIFT, Key::ArrowDown),
            Self::Settings => (Modifiers::COMMAND, Key::Comma),
            Self::Quit => (Modifiers::COMMAND, Key::Q),
        };
        KeyboardShortcut::new(modifiers, key)
    }
}

/// The macOS system menu bar. Menu clicks and their key equivalents arrive as ids
/// on a channel, because AppKit handles them before the window sees the key press.
#[cfg(target_os = "macos")]
mod native_menu {
    use std::sync::{Arc, mpsc};

    use eframe::egui;
    use muda::accelerator::{Accelerator, Code, Modifiers};
    use muda::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};

    use super::{Command, Settings, Theme};

    pub struct NativeMenu {
        _menu: Menu,
        files: CheckMenuItem,
        preview: CheckMenuItem,
        toc: CheckMenuItem,
        themes: Vec<(Theme, CheckMenuItem)>,
        events: mpsc::Receiver<String>,
        /// State the check marks currently show; `None` forces a refresh.
        shown: Option<(bool, bool, bool, Theme)>,
    }

    fn accelerator(command: Command) -> Accelerator {
        let (modifiers, code) = match command {
            Command::New => (Modifiers::META, Code::KeyN),
            Command::Open => (Modifiers::META, Code::KeyO),
            Command::Save => (Modifiers::META, Code::KeyS),
            Command::SaveAs => (Modifiers::META | Modifiers::SHIFT, Code::KeyS),
            Command::CloseTab => (Modifiers::META, Code::KeyW),
            Command::NextTab => (Modifiers::CONTROL, Code::Tab),
            Command::PrevTab => (Modifiers::CONTROL | Modifiers::SHIFT, Code::Tab),
            Command::Find => (Modifiers::META, Code::KeyF),
            Command::FindNext => (Modifiers::META, Code::KeyG),
            Command::FindPrev => (Modifiers::META | Modifiers::SHIFT, Code::KeyG),
            Command::ToggleFiles => (Modifiers::META, Code::KeyB),
            Command::TogglePreview => (Modifiers::META, Code::KeyP),
            Command::ToggleToc => (Modifiers::META, Code::KeyT),
            Command::FontBigger => (Modifiers::CONTROL | Modifiers::SHIFT, Code::ArrowUp),
            Command::FontSmaller => (Modifiers::CONTROL | Modifiers::SHIFT, Code::ArrowDown),
            Command::Settings => (Modifiers::META, Code::Comma),
            Command::Quit => (Modifiers::META, Code::KeyQ),
        };
        Accelerator::new(modifiers, code)
    }

    impl NativeMenu {
        pub fn install(ctx: &egui::Context) -> muda::Result<Self> {
            let item = |label: &str, command: Command| {
                MenuItem::with_id(command.menu_id(), label, true, Some(accelerator(command)))
            };
            let check = |label: &str, command: Command| {
                let accelerator = Some(accelerator(command));
                CheckMenuItem::with_id(command.menu_id(), label, true, false, accelerator)
            };
            let separator = PredefinedMenuItem::separator;

            let app = Submenu::with_items(
                "TinyEditor",
                true,
                &[
                    &PredefinedMenuItem::about(None, None),
                    &separator(),
                    &item("Settings…", Command::Settings),
                    &separator(),
                    &PredefinedMenuItem::hide(None),
                    &PredefinedMenuItem::hide_others(None),
                    &PredefinedMenuItem::show_all(None),
                    &separator(),
                    // Not the predefined Quit: that one terminates without asking
                    // about unsaved changes.
                    &item("Quit TinyEditor", Command::Quit),
                ],
            )?;
            let file = Submenu::with_items(
                "File",
                true,
                &[
                    &item("New", Command::New),
                    &item("Open…", Command::Open),
                    &separator(),
                    &item("Save", Command::Save),
                    &item("Save As…", Command::SaveAs),
                    &separator(),
                    &item("Close Tab", Command::CloseTab),
                ],
            )?;

            // Only the find commands: Cut/Copy/Paste items would have AppKit take
            // their Cmd+C/V/X key equivalents, which the editor handles itself.
            let edit = Submenu::with_items(
                "Edit",
                true,
                &[
                    &item("Find…", Command::Find),
                    &item("Find Next", Command::FindNext),
                    &item("Find Previous", Command::FindPrev),
                ],
            )?;

            let files = check("File List", Command::ToggleFiles);
            let preview = check("Preview", Command::TogglePreview);
            let toc = check("Table of Contents", Command::ToggleToc);
            let themes: Vec<(Theme, CheckMenuItem)> = Theme::ALL
                .into_iter()
                .map(|theme| {
                    let item =
                        CheckMenuItem::with_id(theme.menu_id(), theme.label(), true, false, None);
                    (theme, item)
                })
                .collect();
            let appearance = Submenu::new("Appearance", true);
            for (_, theme_item) in &themes {
                appearance.append(theme_item)?;
            }
            let view = Submenu::with_items(
                "View",
                true,
                &[
                    &files,
                    &preview,
                    &toc,
                    &separator(),
                    &item("Bigger Editor Text", Command::FontBigger),
                    &item("Smaller Editor Text", Command::FontSmaller),
                    &separator(),
                    &appearance,
                ],
            )?;
            let window = Submenu::with_items(
                "Window",
                true,
                &[
                    &PredefinedMenuItem::minimize(None),
                    &PredefinedMenuItem::maximize(None),
                    &separator(),
                    &item("Show Next Tab", Command::NextTab),
                    &item("Show Previous Tab", Command::PrevTab),
                ],
            )?;

            let menu = Menu::with_items(&[&app, &file, &edit, &view, &window])?;
            menu.init_for_nsapp();
            window.set_as_windows_menu_for_nsapp();

            let (sender, events) = mpsc::channel();
            let ctx = ctx.clone();
            MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
                let _ = sender.send(event.id.0);
                ctx.request_repaint();
            })));

            Ok(Self {
                _menu: menu,
                files,
                preview,
                toc,
                themes,
                events,
                shown: None,
            })
        }

        /// Ids of the menu items chosen since the last call.
        pub fn poll(&mut self) -> Vec<String> {
            let ids: Vec<String> = self.events.try_iter().collect();
            if !ids.is_empty() {
                // AppKit toggles a clicked check item by itself; redo all marks.
                self.shown = None;
            }
            ids
        }

        pub fn sync(&mut self, settings: &Settings) {
            let state = (
                settings.show_files,
                settings.show_preview,
                settings.show_toc,
                settings.theme,
            );
            if self.shown == Some(state) {
                return;
            }
            self.files.set_checked(settings.show_files);
            self.preview.set_checked(settings.show_preview);
            self.toc.set_checked(settings.show_toc);
            for (theme, item) in &self.themes {
                item.set_checked(*theme == settings.theme);
            }
            self.shown = Some(state);
        }
    }
}

/// Files handed over by macOS: "Open With" and double-click in Finder, or a file
/// dropped on the Dock icon. They arrive as an `application:openURLs:` call on the
/// application delegate, which belongs to winit and does not implement it, so the
/// method is added to winit's delegate class at run time.
#[cfg(target_os = "macos")]
mod finder_open {
    use std::ffi::{CStr, c_char};
    use std::path::PathBuf;
    use std::sync::{Mutex, OnceLock};

    use eframe::egui;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool, Sel};
    use objc2::{class, msg_send, sel};

    static OPENED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
    static WAKE: OnceLock<egui::Context> = OnceLock::new();

    type OpenUrls = extern "C" fn(&AnyObject, Sel, &AnyObject, &AnyObject);

    extern "C" fn open_urls(_this: &AnyObject, _cmd: Sel, _app: &AnyObject, urls: &AnyObject) {
        let mut paths = Vec::new();
        // SAFETY: AppKit passes an NSArray of NSURL; the messages sent are part of
        // those classes and the returned C string is copied before returning.
        unsafe {
            let count: usize = msg_send![urls, count];
            for i in 0..count {
                let url: *mut AnyObject = msg_send![urls, objectAtIndex: i];
                if url.is_null() {
                    continue;
                }
                let path: *mut AnyObject = msg_send![url, path];
                if path.is_null() {
                    continue;
                }
                let utf8: *const c_char = msg_send![path, UTF8String];
                if !utf8.is_null() {
                    let path = CStr::from_ptr(utf8).to_string_lossy().into_owned();
                    paths.push(PathBuf::from(path));
                }
            }
        }
        if let Ok(mut opened) = OPENED.lock() {
            opened.extend(paths);
        }
        if let Some(ctx) = WAKE.get() {
            ctx.request_repaint();
        }
    }

    /// Call after the event loop is built (winit's delegate exists) and before it
    /// runs (the file a launch was started with is delivered during launch).
    /// Returns `false` if the hook could not be installed.
    pub fn install() -> bool {
        let Some(class) = AnyClass::get("WinitApplicationDelegate") else {
            return false;
        };
        // SAFETY: the function matches the signature and type encoding given for
        // `application:openURLs:` (void; self, _cmd, two objects).
        unsafe {
            let imp: unsafe extern "C" fn() = std::mem::transmute(open_urls as OpenUrls);
            let added = objc2::ffi::class_addMethod(
                class as *const AnyClass as *mut _,
                sel!(application:openURLs:).as_ptr(),
                Some(imp),
                c"v@:@@".as_ptr(),
            );
            // Set the delegate again so AppKit sees what it now responds to.
            let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            let delegate: *mut AnyObject = msg_send![app, delegate];
            if let Some(delegate) = Retained::retain(delegate) {
                let none: *const AnyObject = std::ptr::null();
                let _: () = msg_send![app, setDelegate: none];
                let _: () = msg_send![app, setDelegate: &*delegate];
            }
            Bool::from_raw(added).as_bool()
        }
    }

    /// Lets an arriving file wake the UI.
    pub fn wake_with(ctx: &egui::Context) {
        let _ = WAKE.set(ctx.clone());
    }

    /// The files received since the last call.
    pub fn take() -> Vec<PathBuf> {
        OPENED
            .lock()
            .map(|mut opened| std::mem::take(&mut *opened))
            .unwrap_or_default()
    }
}

/// Where a search moves the selection, relative to where it is now.
#[derive(Clone, Copy)]
enum Jump {
    /// To the match at or after the selection: used while the query is typed.
    Nearest,
    Next,
    Prev,
}

/// Find-in-document bar of the editor.
#[derive(Default)]
struct Find {
    open: bool,
    query: String,
    match_case: bool,
    /// Put the keyboard focus into the search field on the next frame.
    focus: bool,
    jump: Option<Jump>,
    /// Number of matches in the active document, as of the last frame.
    count: usize,
    /// Index and byte range of the match that is selected, if one is.
    current: Option<(usize, std::ops::Range<usize>)>,
}

/// Byte ranges of the non-overlapping occurrences of `query` in `text`.
fn find_matches(text: &str, query: &str, match_case: bool) -> Vec<std::ops::Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    if match_case {
        return text
            .match_indices(query)
            .map(|(start, found)| start..start + found.len())
            .collect();
    }
    // Compared one character at a time, so offsets stay those of `text` even
    // where lowercasing changes the length in bytes.
    let fold = |c: char| c.to_lowercase().next().unwrap_or(c);
    let needle: Vec<char> = query.chars().map(fold).collect();
    let mut matches = Vec::new();
    let mut from = 0;
    while from < text.len() {
        let mut chars = text[from..].char_indices();
        let mut end = Some(from);
        for wanted in &needle {
            match chars.next() {
                Some((offset, c)) if fold(c) == *wanted => {
                    end = Some(from + offset + c.len_utf8());
                }
                _ => {
                    end = None;
                    break;
                }
            }
        }
        match end {
            Some(end) => {
                matches.push(from..end);
                from = end;
            }
            None => from += text[from..].chars().next().map_or(1, char::len_utf8),
        }
    }
    matches
}

/// The editor text as a layout job, with search matches on a coloured background.
fn editor_layout(
    text: &str,
    font: &FontId,
    color: egui::Color32,
    wrap_width: f32,
    matches: &[std::ops::Range<usize>],
    current: Option<&std::ops::Range<usize>>,
) -> egui::text::LayoutJob {
    let mut job = if matches.is_empty() {
        egui::text::LayoutJob::simple(text.to_owned(), font.clone(), color, wrap_width)
    } else {
        let plain = egui::TextFormat::simple(font.clone(), color);
        let mut job = egui::text::LayoutJob::default();
        job.wrap.max_width = wrap_width;
        let mut at = 0;
        for found in matches {
            job.append(&text[at..found.start], 0.0, plain.clone());
            let background = if current == Some(found) {
                egui::Color32::from_rgba_unmultiplied(255, 140, 0, 190)
            } else {
                egui::Color32::from_rgba_unmultiplied(255, 200, 0, 70)
            };
            let format = egui::TextFormat {
                background,
                ..plain.clone()
            };
            job.append(&text[found.clone()], 0.0, format);
            at = found.end;
        }
        job.append(&text[at..], 0.0, plain);
        job
    };
    job.keep_trailing_whitespace = true;
    job
}

/// Where a dragged tab or group would land.
#[derive(Clone, Copy)]
enum DropTarget {
    /// In front of the tab with this index; the number of tabs means the end.
    Before(usize),
    /// Into this group, as its last tab.
    Join(u64),
}

/// Something chosen in the tab bar, carried out once the bar is drawn.
enum TabOp {
    Activate(u64),
    Close(u64),
    New,
    NewGroup(u64),
    SetGroup(u64, Option<u64>),
    Ungroup(u64),
    CloseGroup(u64),
    Drop(TabDrag, DropTarget),
}

/// The Dock icon of the running app, in the variant that matches the theme. The
/// bundle carries the light icon, which is what Finder and Launchpad show.
#[cfg(target_os = "macos")]
mod dock_icon {
    use std::ffi::c_void;

    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};

    static LIGHT: &[u8] = include_bytes!("../assets/icon/icon-light.png");
    static DARK: &[u8] = include_bytes!("../assets/icon/icon-dark.png");

    pub fn set(dark: bool) {
        let png = if dark { DARK } else { LIGHT };
        // SAFETY: called on the main thread (from the UI); the messages belong to
        // NSData, NSImage and NSApplication, and the image is released once the
        // application holds it.
        unsafe {
            let bytes = png.as_ptr().cast::<c_void>();
            let data: *mut AnyObject =
                msg_send![class!(NSData), dataWithBytes: bytes, length: png.len()];
            let image: *mut AnyObject = msg_send![class!(NSImage), alloc];
            let image: *mut AnyObject = msg_send![image, initWithData: data];
            if image.is_null() {
                return;
            }
            let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            let _: () = msg_send![app, setApplicationIconImage: image];
            let _: () = msg_send![image, release];
        }
    }
}

#[derive(Clone)]
enum Action {
    CloseTab(u64),
    Quit,
}

struct App {
    settings: Settings,
    /// Open tabs; never empty.
    docs: Vec<Document>,
    active: usize,
    next_id: u64,
    cache: CommonMarkCache,
    sys: Option<SystemFonts>,
    files: Vec<Entry>,
    files_truncated: bool,
    status: String,
    pending: Option<Action>,
    show_settings: bool,
    font_filter: String,
    file_filter: String,
    allow_close: bool,
    title: String,
    /// Selection last copied to the clipboard, to copy each selection only once.
    copied_selection: Option<(u64, std::ops::Range<usize>)>,
    last_disk_check: Instant,
    groups: Vec<TabGroup>,
    next_group_id: u64,
    tab_drag: Option<TabDrag>,
    /// Id of the active tab the tab bar last scrolled into view.
    revealed_tab: Option<u64>,
    /// Whether the Dock shows the dark icon; `None` until it is first set.
    #[cfg(target_os = "macos")]
    dock_dark: Option<bool>,
    find: Find,
    /// Widget id of the active document's text field, as of the last frame.
    editor_id: Option<egui::Id>,
    #[cfg(target_os = "macos")]
    native_menu: Option<native_menu::NativeMenu>,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let settings = Settings::load();
        let sys = (settings.editor_font.is_some() || settings.preview_font.is_some())
            .then(SystemFonts::load);
        apply_fonts(&cc.egui_ctx, &settings, sys.as_ref());
        cc.egui_ctx.set_theme(settings.theme.preference());
        #[cfg(target_os = "macos")]
        finder_open::wake_with(&cc.egui_ctx);

        let mut app = Self {
            settings,
            docs: vec![Document::default()],
            active: 0,
            next_id: 1,
            cache: CommonMarkCache::default(),
            sys,
            files: Vec::new(),
            files_truncated: false,
            status: String::new(),
            pending: None,
            show_settings: false,
            font_filter: String::new(),
            file_filter: String::new(),
            allow_close: false,
            title: String::new(),
            copied_selection: None,
            last_disk_check: Instant::now(),
            groups: Vec::new(),
            next_group_id: 1,
            tab_drag: None,
            revealed_tab: None,
            #[cfg(target_os = "macos")]
            dock_dark: None,
            find: Find::default(),
            editor_id: None,
            #[cfg(target_os = "macos")]
            native_menu: native_menu::NativeMenu::install(&cc.egui_ctx)
                .inspect_err(|e| eprintln!("system menu unavailable, using in-window menu: {e}"))
                .ok(),
        };
        app.rescan();
        for path in app.settings.open_files.clone() {
            if path.is_file() {
                app.open(&path);
            }
        }
        app.status.clear();
        for saved in app.settings.tab_groups.clone() {
            let id = app.next_group_id;
            app.next_group_id += 1;
            for doc in &mut app.docs {
                if doc.path.as_ref().is_some_and(|p| saved.files.contains(p)) {
                    doc.group = Some(id);
                }
            }
            app.groups.push(TabGroup {
                id,
                name: saved.name,
                color: saved.color,
                collapsed: saved.collapsed,
            });
        }
        app.tidy_groups();
        if let Some(active) = app.settings.active_file.clone() {
            app.activate_path(&active);
        }
        if let Some(arg) = std::env::args_os().nth(1) {
            app.open(Path::new(&arg));
        }
        app
    }

    fn rescan(&mut self) {
        let mut budget = MAX_TREE_ENTRIES;
        self.files = match &self.settings.home_dir {
            Some(dir) => scan(dir, 0, self.settings.show_all_files, &mut budget),
            None => Vec::new(),
        };
        self.files_truncated = budget == 0;
    }

    fn doc(&self) -> &Document {
        &self.docs[self.active]
    }

    fn activate_path(&mut self, path: &Path) -> bool {
        match self
            .docs
            .iter()
            .position(|d| d.path.as_deref() == Some(path))
        {
            Some(i) => {
                self.active = i;
                true
            }
            None => false,
        }
    }

    /// Shows `doc` in a new tab, reusing the current tab if it is an untouched blank.
    fn add_doc(&mut self, mut doc: Document) {
        doc.id = self.next_id;
        self.next_id += 1;
        let current = self.doc();
        if current.path.is_none() && !current.dirty && current.text.is_empty() {
            doc.group = current.group;
            self.docs[self.active] = doc;
        } else {
            self.docs.push(doc);
            self.active = self.docs.len() - 1;
        }
    }

    /// Opens `path` in a tab, or switches to its tab if it is already open.
    fn open(&mut self, path: &Path) {
        if self.activate_path(path) {
            return;
        }
        match Document::load(path) {
            Ok(doc) => {
                self.add_doc(doc);
                self.status.clear();
            }
            Err(e) => self.status = format!("{}: {e}", path.display()),
        }
    }

    /// Replaces tab `i` with the file's current contents, keeping its tab identity.
    fn reload(&mut self, i: usize) {
        let Some(path) = self.docs[i].path.clone() else {
            return;
        };
        match Document::load(&path) {
            Ok(fresh) => {
                let id = self.docs[i].id;
                let group = self.docs[i].group;
                self.docs[i] = Document { id, group, ..fresh };
            }
            Err(e) => self.status = format!("{}: {e}", path.display()),
        }
    }

    /// Picks up changes made to tab `i`'s file by someone else. An unedited tab is
    /// reloaded; a tab with unsaved edits is flagged so neither version is lost.
    fn check_disk(&mut self, i: usize) {
        let doc = &mut self.docs[i];
        let (Some(path), Some(known)) = (doc.path.clone(), doc.disk) else {
            return;
        };
        // A missing file is ignored: sync services briefly remove files while
        // replacing them, and the user may still want to save this copy.
        let Ok(meta) = fs::metadata(&path) else {
            return;
        };
        if !known.stale(&meta) {
            return;
        }
        let Ok(fresh) = Document::load(&path) else {
            return;
        };
        let current = fresh.disk.expect("loaded documents have a disk state");
        if current.hash == known.hash {
            doc.disk = Some(current); // only the timestamp changed
            return;
        }
        let name = doc.name();
        if !doc.dirty || doc.text == fresh.text {
            let id = doc.id;
            let group = doc.group;
            *doc = Document { id, group, ..fresh };
            self.status = format!("Reloaded “{name}”: it changed on disk.");
        } else {
            doc.disk = Some(current);
            doc.conflict = true;
            self.status = format!("“{name}” changed on disk while you were editing it.");
        }
    }

    fn check_all_disks(&mut self, ctx: &egui::Context) {
        let regained_focus = ctx.input(|i| {
            i.events
                .iter()
                .any(|e| matches!(e, egui::Event::WindowFocused(true)))
        });
        if regained_focus || self.last_disk_check.elapsed() >= DISK_POLL {
            self.last_disk_check = Instant::now();
            for i in 0..self.docs.len() {
                self.check_disk(i);
            }
        }
        ctx.request_repaint_after(DISK_POLL);
    }

    fn open_dialog(&mut self) {
        if let Some(paths) = self.dialog().pick_files() {
            for path in paths {
                self.open(&path);
            }
        }
    }

    fn close_tab(&mut self, id: u64) {
        let Some(i) = self.docs.iter().position(|d| d.id == id) else {
            return;
        };
        self.docs.remove(i);
        if self.docs.is_empty() {
            self.docs.push(Document::default());
            self.active = 0;
            self.add_doc(Document::default());
        }
        if self.active > i || self.active >= self.docs.len() {
            self.active = self.active.saturating_sub(1);
        }
        self.tidy_groups();
    }

    /// Restores the group invariants after tabs were moved, added or closed: the
    /// tabs of a group are neighbours and a group without tabs does not exist.
    fn tidy_groups(&mut self) {
        let active = self.doc().id;
        for doc in &mut self.docs {
            if doc
                .group
                .is_some_and(|id| !self.groups.iter().any(|g| g.id == id))
            {
                doc.group = None;
            }
        }
        regroup(&mut self.docs);
        self.groups
            .retain(|group| self.docs.iter().any(|d| d.group == Some(group.id)));
        self.active = self.docs.iter().position(|d| d.id == active).unwrap_or(0);
    }

    /// Starts a group with the tab `doc_id` as its only member.
    fn new_group(&mut self, doc_id: u64) {
        let id = self.next_group_id;
        self.next_group_id += 1;
        let color = (0..GROUP_COLORS.len())
            .find(|c| !self.groups.iter().any(|g| g.color == *c))
            .unwrap_or(id as usize % GROUP_COLORS.len());
        self.groups.push(TabGroup {
            id,
            name: format!("Group {id}"),
            color,
            collapsed: false,
        });
        self.set_group(doc_id, Some(id));
    }

    fn set_group(&mut self, doc_id: u64, group: Option<u64>) {
        let Some(from) = self.docs.iter().position(|d| d.id == doc_id) else {
            return;
        };
        if group.is_none() && self.docs[from].group.is_some() {
            // Leaving a group: step out behind its last tab.
            let own = self.docs[from].group;
            let end = from
                + self.docs[from..]
                    .iter()
                    .take_while(|d| d.group == own)
                    .count();
            let mut doc = self.docs.remove(from);
            doc.group = None;
            self.docs.insert(end - 1, doc);
            self.active = self.docs.iter().position(|d| d.id == doc_id).unwrap_or(0);
        } else {
            self.docs[from].group = group;
        }
        self.tidy_groups();
    }

    /// Closes the tabs of a group, except those with unsaved changes.
    fn close_group(&mut self, group: u64) {
        let ids: Vec<u64> = self
            .docs
            .iter()
            .filter(|d| d.group == Some(group) && !d.dirty)
            .map(|d| d.id)
            .collect();
        for id in ids {
            self.close_tab(id);
        }
        let kept = self.docs.iter().filter(|d| d.group == Some(group)).count();
        if kept > 0 {
            self.status = format!("Kept {kept} tab(s) with unsaved changes open.");
        }
    }

    fn drop_tab_drag(&mut self, drag: TabDrag, target: DropTarget) {
        let active = self.doc().id;
        match (drag, target) {
            (TabDrag::Tab(id), DropTarget::Join(group)) => {
                self.set_group(id, Some(group));
                return;
            }
            (TabDrag::Tab(id), DropTarget::Before(to)) => {
                if let Some(from) = self.docs.iter().position(|d| d.id == id) {
                    move_tab(&mut self.docs, from, to);
                }
            }
            (TabDrag::Group(group), DropTarget::Before(to)) => {
                move_group(&mut self.docs, group, to);
            }
            (TabDrag::Group(_), DropTarget::Join(_)) => {}
        }
        self.active = self.docs.iter().position(|d| d.id == active).unwrap_or(0);
        self.tidy_groups();
    }

    fn switch_tab(&mut self, step: isize) {
        let len = self.docs.len() as isize;
        self.active = (self.active as isize + step).rem_euclid(len) as usize;
    }

    fn dialog(&self) -> rfd::FileDialog {
        let dialog = rfd::FileDialog::new().add_filter("Markdown", &EXTENSIONS);
        let dir = self
            .doc()
            .path
            .as_deref()
            .and_then(Path::parent)
            .or(self.settings.home_dir.as_deref());
        match dir {
            Some(dir) => dialog.set_directory(dir),
            None => dialog,
        }
    }

    /// Saves the active tab. Returns `true` if the content was written to disk.
    fn save(&mut self, force_dialog: bool) -> bool {
        if !force_dialog {
            // Never silently overwrite a newer version made elsewhere.
            self.check_disk(self.active);
            if self.doc().conflict {
                self.status = format!(
                    "Not saved: “{}” changed on disk. Reload it or keep your version first.",
                    self.doc().name()
                );
                return false;
            }
        }
        let path = match (&self.doc().path, force_dialog) {
            (Some(p), false) => p.clone(),
            _ => match self.dialog().set_file_name(self.doc().name()).save_file() {
                Some(p) => p,
                None => return false,
            },
        };
        match self.docs[self.active].write(&path) {
            Ok(()) => {
                self.status = "Saved.".to_owned();
                self.rescan();
                true
            }
            Err(e) => {
                self.status = e;
                false
            }
        }
    }

    /// Saves whatever `action` is about to throw away. `false` if a save was cancelled.
    fn save_for(&mut self, action: &Action) -> bool {
        match action {
            Action::CloseTab(id) => match self.docs.iter().position(|d| d.id == *id) {
                Some(i) => {
                    self.active = i;
                    self.save(false)
                }
                None => true,
            },
            Action::Quit => {
                for i in 0..self.docs.len() {
                    if self.docs[i].dirty {
                        self.active = i;
                        if !self.save(false) {
                            return false;
                        }
                    }
                }
                true
            }
        }
    }

    fn request(&mut self, ctx: &egui::Context, action: Action) {
        let unsaved = match &action {
            Action::CloseTab(id) => self.docs.iter().any(|d| d.id == *id && d.dirty),
            Action::Quit => self.docs.iter().any(|d| d.dirty),
        };
        if unsaved {
            self.pending = Some(action);
        } else {
            self.perform(ctx, action);
        }
    }

    fn perform(&mut self, ctx: &egui::Context, action: Action) {
        match action {
            Action::CloseTab(id) => self.close_tab(id),
            Action::Quit => {
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    /// Mirrors the open tabs into the settings so they are restored next launch.
    fn sync_session(&mut self) {
        let open: Vec<PathBuf> = self.docs.iter().filter_map(|d| d.path.clone()).collect();
        if self.settings.open_files != open {
            self.settings.open_files = open;
        }
        if self.settings.active_file != self.doc().path {
            self.settings.active_file = self.doc().path.clone();
        }
        let groups: Vec<SavedGroup> = self
            .groups
            .iter()
            .map(|group| SavedGroup {
                name: group.name.clone(),
                color: group.color,
                collapsed: group.collapsed,
                files: self
                    .docs
                    .iter()
                    .filter(|d| d.group == Some(group.id))
                    .filter_map(|d| d.path.clone())
                    .collect(),
            })
            .collect();
        if self.settings.tab_groups != groups {
            self.settings.tab_groups = groups;
        }
    }

    fn settings_changed(&mut self, ctx: &egui::Context, before: &Settings) {
        if self.settings == *before {
            return;
        }
        if self.settings.editor_font != before.editor_font
            || self.settings.preview_font != before.preview_font
        {
            apply_fonts(ctx, &self.settings, self.sys.as_ref());
        }
        if self.settings.theme != before.theme {
            ctx.set_theme(self.settings.theme.preference());
        }
        if self.settings.home_dir != before.home_dir
            || self.settings.show_all_files != before.show_all_files
        {
            self.rescan();
        }
        if let Err(e) = self.settings.save() {
            self.status = format!("Cannot save settings: {e}");
        }
    }

    fn step_editor_font(&mut self, step: f32) {
        let size = (self.settings.editor_size + step).round();
        self.settings.editor_size = size.clamp(FONT_SIZE_RANGE.0, FONT_SIZE_RANGE.1);
    }

    /// The text selected in the editor, if it is non-empty and on one line.
    fn editor_selection(&self, ctx: &egui::Context) -> Option<String> {
        let state = egui::TextEdit::load_state(ctx, self.editor_id?)?;
        let range = state
            .cursor
            .char_range()
            .filter(|range| !range.is_empty())?;
        let text = egui::TextBuffer::char_range(&self.doc().text, range.as_sorted_char_range());
        (!text.contains('\n')).then(|| text.to_owned())
    }

    /// Opens the find bar, searching for the selected text if there is any.
    fn open_find(&mut self, ctx: &egui::Context) {
        if let Some(selection) = self.editor_selection(ctx) {
            self.find.query = selection;
        }
        self.find.open = true;
        self.find.focus = true;
        self.find.jump = Some(Jump::Nearest);
    }

    fn find_step(&mut self, jump: Jump) {
        // With nothing to search for yet, ask for it.
        self.find.focus |= !self.find.open || self.find.query.is_empty();
        self.find.open = true;
        self.find.jump = Some(jump);
    }

    /// Closes the find bar and hands the keyboard back to the editor.
    fn close_find(&mut self, ctx: &egui::Context) {
        self.find.open = false;
        self.find.jump = None;
        let current = self.find.current.take();
        let Some(id) = self.editor_id else {
            return;
        };
        // Leave the match selected, so typing or copying carries on from it.
        let text = &self.doc().text;
        if let Some((_, found)) = current
            && text.is_char_boundary(found.start)
            && text.is_char_boundary(found.end)
            && found.end <= text.len()
        {
            let start = text[..found.start].chars().count();
            let end = start + text[found].chars().count();
            let range = egui::text::CCursorRange::two(
                egui::text::CCursor::new(start),
                egui::text::CCursor::new(end),
            );
            let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
            state.cursor.set_char_range(Some(range));
            state.store(ctx, id);
            self.copied_selection = Some((self.doc().id, start..end));
        }
        ctx.memory_mut(|memory| memory.request_focus(id));
    }

    fn run(&mut self, ctx: &egui::Context, command: Command) {
        match command {
            Command::New => self.add_doc(Document::default()),
            Command::Open => self.open_dialog(),
            Command::Save => {
                self.save(false);
            }
            Command::SaveAs => {
                self.save(true);
            }
            Command::CloseTab => self.request(ctx, Action::CloseTab(self.doc().id)),
            Command::NextTab => self.switch_tab(1),
            Command::PrevTab => self.switch_tab(-1),
            Command::Find => self.open_find(ctx),
            Command::FindNext => self.find_step(Jump::Next),
            Command::FindPrev => self.find_step(Jump::Prev),
            Command::ToggleFiles => self.settings.show_files = !self.settings.show_files,
            Command::TogglePreview => self.settings.show_preview = !self.settings.show_preview,
            Command::ToggleToc => {
                self.settings.show_toc = !self.settings.show_toc;
                // The contents panel lives inside the preview.
                self.settings.show_preview |= self.settings.show_toc;
            }
            Command::FontBigger => self.step_editor_font(1.0),
            Command::FontSmaller => self.step_editor_font(-1.0),
            Command::Settings => self.show_settings = !self.show_settings,
            Command::Quit => self.request(ctx, Action::Quit),
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        let hit = |shortcut: KeyboardShortcut| ctx.input_mut(|i| i.consume_shortcut(&shortcut));
        if self.find.open
            && !self.show_settings
            && hit(KeyboardShortcut::new(Modifiers::NONE, Key::Escape))
        {
            self.close_find(ctx);
        }
        if let Some(command) = Command::ALL.into_iter().find(|c| hit(c.shortcut())) {
            self.run(ctx, command);
        } else if hit(KeyboardShortcut::new(
            Modifiers::COMMAND | Modifiers::SHIFT,
            Key::OpenBracket,
        )) {
            self.switch_tab(-1);
        } else if hit(KeyboardShortcut::new(
            Modifiers::COMMAND | Modifiers::SHIFT,
            Key::CloseBracket,
        )) {
            self.switch_tab(1);
        }
    }

    /// Runs what was chosen in the system menu bar and refreshes its check marks.
    /// Returns `false` if there is no system menu, so the in-window one is needed.
    #[cfg(target_os = "macos")]
    fn native_menu_frame(&mut self, ctx: &egui::Context) -> bool {
        let Some(menu) = &mut self.native_menu else {
            return false;
        };
        for id in menu.poll() {
            if self.pending.is_some() {
                continue; // a dialog is waiting for an answer
            }
            if let Some(command) = Command::ALL.into_iter().find(|c| c.menu_id() == id) {
                self.run(ctx, command);
            } else if let Some(theme) = Theme::ALL.into_iter().find(|t| t.menu_id() == id) {
                self.settings.theme = theme;
            }
        }
        if let Some(menu) = &mut self.native_menu {
            menu.sync(&self.settings);
        }
        true
    }

    #[cfg(not(target_os = "macos"))]
    fn native_menu_frame(&mut self, _ctx: &egui::Context) -> bool {
        false
    }

    fn menu_item(&mut self, ui: &mut egui::Ui, label: &str, command: Command) {
        let shortcut = ui.ctx().format_shortcut(&command.shortcut());
        if ui
            .add(egui::Button::new(label).shortcut_text(shortcut))
            .clicked()
        {
            let ctx = ui.ctx().clone();
            self.run(&ctx, command);
        }
    }

    fn menu_bar(&mut self, ui: &mut egui::Ui) {
        let check = |on: bool, label: &str| format!("{} {label}", if on { "☑" } else { "☐" });
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                self.menu_item(ui, "New", Command::New);
                self.menu_item(ui, "Open…", Command::Open);
                ui.separator();
                self.menu_item(ui, "Save", Command::Save);
                self.menu_item(ui, "Save As…", Command::SaveAs);
                ui.separator();
                self.menu_item(ui, "Close Tab", Command::CloseTab);
                ui.separator();
                self.menu_item(ui, "Settings…", Command::Settings);
                ui.separator();
                self.menu_item(ui, "Quit", Command::Quit);
            });
            ui.menu_button("Edit", |ui| {
                self.menu_item(ui, "Find…", Command::Find);
                self.menu_item(ui, "Find Next", Command::FindNext);
                self.menu_item(ui, "Find Previous", Command::FindPrev);
            });
            ui.menu_button("View", |ui| {
                let files = check(self.settings.show_files, "File List");
                self.menu_item(ui, &files, Command::ToggleFiles);
                let preview = check(self.settings.show_preview, "Preview");
                self.menu_item(ui, &preview, Command::TogglePreview);
                let toc = check(self.settings.show_toc, "Table of Contents");
                self.menu_item(ui, &toc, Command::ToggleToc);
                ui.separator();
                self.menu_item(ui, "Next Tab", Command::NextTab);
                self.menu_item(ui, "Previous Tab", Command::PrevTab);
                ui.separator();
                self.menu_item(ui, "Bigger Editor Text", Command::FontBigger);
                self.menu_item(ui, "Smaller Editor Text", Command::FontSmaller);
                ui.separator();
                ui.menu_button("Appearance", |ui| {
                    for theme in Theme::ALL {
                        ui.radio_value(&mut self.settings.theme, theme, theme.label());
                    }
                });
            });
        });
    }

    fn tab_bar(&mut self, ui: &mut egui::Ui) {
        /// A tab, or a collapsed group, as a place something can be dropped at.
        struct Spot {
            /// Index of its first tab.
            start: usize,
            rect: egui::Rect,
            /// Where the drop marker goes when dropping in front of it.
            left: f32,
            /// Chip of the group this spot opens, with the group's id.
            chip: Option<(u64, f32)>,
        }

        let ctx = ui.ctx().clone();
        let mut ops: Vec<TabOp> = Vec::new();
        let mut spots: Vec<Spot> = Vec::new();
        let mut chips: Vec<(u64, egui::Rect)> = Vec::new();
        let names: Vec<(u64, String)> =
            self.groups.iter().map(|g| (g.id, g.name.clone())).collect();
        let drag = self.tab_drag;
        if drag.is_some() && !ctx.input(|i| i.pointer.any_down() || i.pointer.any_released()) {
            self.tab_drag = None; // the drag ended somewhere we did not see
        }
        let docs = &self.docs;
        let groups = &mut self.groups;
        let active = self.active;
        let mut started = None;

        // No scroll bar: it would cover the tab names. The bar scrolls with the
        // wheel or trackpad, and the active tab is brought into view when it changes.
        let reveal = self.revealed_tab != Some(docs[active].id);
        self.revealed_tab = Some(docs[active].id);
        egui::ScrollArea::horizontal()
            .id_salt("tabs")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let mut i = 0;
                    while i < docs.len() {
                        let group_id = docs[i].group;
                        let end = match group_id {
                            Some(_) => {
                                i + docs[i..].iter().take_while(|d| d.group == group_id).count()
                            }
                            None => i + 1,
                        };
                        let mut color = None;
                        let mut collapsed = false;
                        let mut chip_rect = None;
                        if let Some(group) = groups.iter_mut().find(|g| Some(g.id) == group_id) {
                            let fill = GROUP_COLORS[group.color % GROUP_COLORS.len()].1;
                            color = Some(fill);
                            collapsed = group.collapsed;
                            let label = match (group.name.trim(), collapsed) {
                                ("", false) => "  ".to_owned(),
                                ("", true) => format!("{}", end - i),
                                (name, false) => name.to_owned(),
                                (name, true) => format!("{name}  {}", end - i),
                            };
                            let text = egui::RichText::new(label)
                                .color(egui::Color32::WHITE)
                                .strong();
                            let chip = ui
                                .push_id(("group", group.id), |ui| {
                                    ui.add(
                                        egui::Button::new(text)
                                            .fill(fill)
                                            .corner_radius(8)
                                            .sense(egui::Sense::click_and_drag()),
                                    )
                                })
                                .inner;
                            if chip.clicked() {
                                group.collapsed = !group.collapsed;
                            }
                            if chip.drag_started() {
                                started = Some(TabDrag::Group(group.id));
                            }
                            chip.context_menu(|ui| {
                                ui.label("Group name");
                                ui.add(
                                    egui::TextEdit::singleline(&mut group.name)
                                        .desired_width(160.0),
                                );
                                ui.horizontal(|ui| {
                                    for (index, (name, swatch)) in GROUP_COLORS.iter().enumerate() {
                                        let chosen = group.color == index;
                                        let mark = if chosen { "•" } else { " " };
                                        let dot = egui::Button::new(
                                            egui::RichText::new(mark).color(egui::Color32::WHITE),
                                        )
                                        .fill(*swatch)
                                        .corner_radius(8)
                                        .min_size(egui::vec2(18.0, 18.0));
                                        if ui.add(dot).on_hover_text(*name).clicked() {
                                            group.color = index;
                                        }
                                    }
                                });
                                ui.separator();
                                if ui.button("Ungroup").clicked() {
                                    ops.push(TabOp::Ungroup(group.id));
                                }
                                if ui.button("Close Group").clicked() {
                                    ops.push(TabOp::CloseGroup(group.id));
                                }
                            });
                            let hint = if collapsed {
                                "Click to expand. Right-click to rename, recolour or ungroup."
                            } else {
                                "Click to collapse. Right-click to rename, recolour or ungroup."
                            };
                            let chip = chip.on_hover_text(hint);
                            chips.push((group.id, chip.rect));
                            chip_rect = Some(chip.rect);
                        }

                        let mut collapsed_rect = chip_rect.filter(|_| collapsed);
                        for (j, doc) in docs.iter().enumerate().take(end).skip(i) {
                            // A collapsed group still shows the tab being edited.
                            if collapsed && j != active {
                                continue;
                            }
                            let rect = ui
                                .push_id(doc.id, |ui| {
                                    let mark = if doc.dirty { " •" } else { "" };
                                    let label = format!("{}{mark}", doc.name());
                                    let mut tab = ui.add(
                                        egui::Button::selectable(j == active, label)
                                            .sense(egui::Sense::click_and_drag()),
                                    );
                                    if let Some(path) = &doc.path {
                                        tab = tab.on_hover_text(path.display().to_string());
                                    }
                                    if tab.clicked() {
                                        ops.push(TabOp::Activate(doc.id));
                                    }
                                    if tab.drag_started() {
                                        started = Some(TabDrag::Tab(doc.id));
                                    }
                                    tab.context_menu(|ui| {
                                        if ui.button("Add to New Group").clicked() {
                                            ops.push(TabOp::NewGroup(doc.id));
                                        }
                                        for (id, name) in &names {
                                            if doc.group == Some(*id) {
                                                continue;
                                            }
                                            let name = if name.trim().is_empty() {
                                                "unnamed group"
                                            } else {
                                                name.as_str()
                                            };
                                            if ui.button(format!("Move to “{name}”")).clicked()
                                            {
                                                ops.push(TabOp::SetGroup(doc.id, Some(*id)));
                                            }
                                        }
                                        if doc.group.is_some()
                                            && ui.button("Remove from Group").clicked()
                                        {
                                            ops.push(TabOp::SetGroup(doc.id, None));
                                        }
                                        ui.separator();
                                        if ui.button("Close Tab").clicked() {
                                            ops.push(TabOp::Close(doc.id));
                                        }
                                    });
                                    let close_button =
                                        ui.small_button("×").on_hover_text("Close tab (Cmd+W)");
                                    if close_button.clicked() || tab.middle_clicked() {
                                        ops.push(TabOp::Close(doc.id));
                                    }
                                    tab.rect.union(close_button.rect)
                                })
                                .inner;
                            if j == active && reveal {
                                // The whole tab, close button included.
                                ui.scroll_to_rect(rect.expand2(egui::vec2(8.0, 0.0)), None);
                            }
                            if let Some(color) = color {
                                let y = rect.bottom() + 2.0;
                                ui.painter().hline(
                                    rect.x_range(),
                                    y,
                                    egui::Stroke::new(2.0, color),
                                );
                            }
                            match &mut collapsed_rect {
                                Some(whole) => *whole = whole.union(rect),
                                None => {
                                    let first = j == i;
                                    spots.push(Spot {
                                        start: j,
                                        rect,
                                        left: rect.left(),
                                        chip: group_id
                                            .zip(chip_rect)
                                            .filter(|_| first)
                                            .map(|(id, chip)| (id, chip.left())),
                                    });
                                    ui.separator();
                                }
                            }
                        }
                        if let Some(rect) = collapsed_rect {
                            spots.push(Spot {
                                start: i,
                                rect,
                                left: rect.left(),
                                chip: None,
                            });
                            ui.separator();
                        }
                        i = end;
                    }
                    if ui
                        .small_button("+")
                        .on_hover_text("New tab (Cmd+N)")
                        .clicked()
                    {
                        ops.push(TabOp::New);
                    }

                    // Where the thing being dragged would land, and the drop itself.
                    let pointer = ui.input(|i| i.pointer.interact_pos());
                    if let (Some(drag), Some(pointer)) = (drag, pointer) {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                        let own_group = match drag {
                            TabDrag::Tab(id) => {
                                docs.iter().find(|d| d.id == id).and_then(|d| d.group)
                            }
                            TabDrag::Group(id) => Some(id),
                        };
                        let stroke = egui::Stroke::new(2.0, ui.visuals().selection.bg_fill);
                        let over_chip = chips
                            .iter()
                            .find(|(id, rect)| {
                                matches!(drag, TabDrag::Tab(_))
                                    && Some(*id) != own_group
                                    && rect.contains(pointer)
                            })
                            .copied();
                        let target = if let Some((id, rect)) = over_chip {
                            ui.painter().rect_stroke(
                                rect.expand(2.0),
                                8,
                                stroke,
                                egui::StrokeKind::Outside,
                            );
                            DropTarget::Join(id)
                        } else {
                            let spot = spots.iter().find(|s| pointer.x < s.rect.center().x);
                            let x = match spot {
                                // In front of a group the marker goes before its
                                // chip, unless the drop stays inside that group.
                                Some(spot) => match spot.chip {
                                    Some((id, chip_left))
                                        if Some(id) != own_group
                                            || matches!(drag, TabDrag::Group(_)) =>
                                    {
                                        chip_left
                                    }
                                    _ => spot.left,
                                },
                                None => spots.last().map_or(0.0, |s| s.rect.right() + 6.0),
                            } - 3.0;
                            ui.painter().vline(x, ui.max_rect().y_range(), stroke);
                            DropTarget::Before(spot.map_or(docs.len(), |s| s.start))
                        };
                        if ui.input(|i| i.pointer.any_released()) {
                            ops.push(TabOp::Drop(drag, target));
                        }
                    }
                });
            });

        if started.is_some() {
            self.tab_drag = started;
        }
        for op in ops {
            match op {
                TabOp::Activate(id) => {
                    if let Some(i) = self.docs.iter().position(|d| d.id == id) {
                        self.active = i;
                    }
                }
                TabOp::Close(id) => self.request(&ctx, Action::CloseTab(id)),
                TabOp::New => self.add_doc(Document::default()),
                TabOp::NewGroup(id) => self.new_group(id),
                TabOp::SetGroup(id, group) => self.set_group(id, group),
                TabOp::Ungroup(group) => {
                    self.groups.retain(|g| g.id != group);
                    self.tidy_groups();
                }
                TabOp::CloseGroup(group) => self.close_group(group),
                TabOp::Drop(drag, target) => {
                    self.tab_drag = None;
                    self.drop_tab_drag(drag, target);
                }
            }
        }
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        let doc = &self.docs[self.active];
        ui.horizontal(|ui| {
            let path = match &doc.path {
                Some(p) => p.display().to_string(),
                None => doc.name(),
            };
            ui.label(path);
            if doc.dirty {
                ui.label("● modified");
            }
            if !self.status.is_empty() {
                ui.separator();
                ui.label(&self.status);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label("UTF-8");
                ui.separator();
                ui.label(format!("{} characters", doc.text.chars().count()));
            });
        });
    }

    fn file_panel(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let active_path = self.doc().path.clone();
        let Some(home) = self.settings.home_dir.clone() else {
            if panel_header(ui, "Files", "Hide file list (Cmd+B)", |_| {}) {
                self.settings.show_files = false;
            }
            ui.label("No home folder set.");
            if ui.button("Choose Folder…").clicked() {
                self.pick_home(&ctx);
            }
            return;
        };
        let name = home
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| home.display().to_string());
        let mut refresh = false;
        if panel_header(ui, &name, "Hide file list (Cmd+B)", |ui| {
            refresh = ui.small_button("⟳").on_hover_text("Refresh").clicked();
        }) {
            self.settings.show_files = false;
        }
        if refresh {
            self.rescan();
        }
        ui.horizontal(|ui| {
            let clear_width = if self.file_filter.is_empty() {
                0.0
            } else {
                24.0
            };
            ui.add(
                egui::TextEdit::singleline(&mut self.file_filter)
                    .hint_text("Filter files…")
                    .desired_width(ui.available_width() - clear_width),
            );
            if !self.file_filter.is_empty()
                && ui.small_button("×").on_hover_text("Clear filter").clicked()
            {
                self.file_filter.clear();
            }
        });
        ui.add_space(2.0);

        // With a filter the tree collapses into a flat list of matching files,
        // matched against (and labelled with) the path relative to the home folder.
        let needle = self.file_filter.trim().to_lowercase();
        let mut clicked = None;
        let mut toggled = None;
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                let mut shown = 0;
                // Depth of the nearest collapsed ancestor; deeper entries are hidden.
                let mut hidden_below: Option<usize> = None;
                for entry in &self.files {
                    let label = if needle.is_empty() {
                        if hidden_below.is_some_and(|depth| entry.depth > depth) {
                            continue;
                        }
                        hidden_below = None;
                        entry.name.clone()
                    } else {
                        let relative = entry.path.strip_prefix(&home).unwrap_or(&entry.path);
                        let relative = relative.to_string_lossy().into_owned();
                        if entry.is_dir || !relative.to_lowercase().contains(&needle) {
                            continue;
                        }
                        relative
                    };
                    shown += 1;
                    ui.horizontal(|ui| {
                        if needle.is_empty() {
                            ui.add_space(entry.depth as f32 * 12.0);
                        }
                        if entry.is_dir {
                            let collapsed = self.settings.collapsed_dirs.contains(&entry.path);
                            if collapsed {
                                hidden_below = Some(entry.depth);
                            }
                            let arrow = if collapsed { "⏵" } else { "⏷" };
                            let text = egui::RichText::new(format!("{arrow} {label}")).weak();
                            let row = egui::Label::new(text)
                                .selectable(false)
                                .sense(egui::Sense::click());
                            if ui
                                .add(row)
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                toggled = Some(entry.path.clone());
                            }
                        } else {
                            let current = active_path.as_deref() == Some(entry.path.as_path());
                            if ui.selectable_label(current, label).clicked() && !current {
                                clicked = Some(entry.path.clone());
                            }
                        }
                    });
                }
                if shown == 0 {
                    ui.weak(if !needle.is_empty() {
                        "No matching files."
                    } else if self.settings.show_all_files {
                        "This folder is empty."
                    } else {
                        "No Markdown files in this folder."
                    });
                }
                if self.files_truncated {
                    ui.weak(format!("List cut off after {MAX_TREE_ENTRIES} entries."));
                }
            });
        if let Some(dir) = toggled {
            if !self.settings.collapsed_dirs.remove(&dir) {
                self.settings.collapsed_dirs.insert(dir);
            }
        }
        if let Some(path) = clicked {
            self.open(&path);
        }
    }

    fn pick_home(&mut self, ctx: &egui::Context) {
        let before = self.settings.clone();
        let mut dialog = rfd::FileDialog::new();
        if let Some(dir) = &self.settings.home_dir {
            dialog = dialog.set_directory(dir);
        }
        if let Some(dir) = dialog.pick_folder() {
            self.settings.home_dir = Some(dir);
            self.settings_changed(ctx, &before);
        }
    }

    fn preview_panel(&mut self, ui: &mut egui::Ui) {
        // Some(true) collapses every section, Some(false) expands them.
        let mut set_all = None;
        let show_toc = &mut self.settings.show_toc;
        let close = panel_header(ui, "Preview", "Hide preview (Cmd+P)", |ui| {
            ui.toggle_value(show_toc, "Contents")
                .on_hover_text("Table of contents (Cmd+T)");
            if ui.small_button("Collapse All").clicked() {
                set_all = Some(true);
            }
            if ui.small_button("Expand All").clicked() {
                set_all = Some(false);
            }
        });
        if close {
            self.settings.show_preview = false;
        }

        let size = self.settings.preview_size;
        let heading_size = size * 1.5;
        let family = FontFamily::Name(PREVIEW_FAMILY.into());
        let styles = &mut ui.style_mut().text_styles;
        styles.insert(TextStyle::Body, FontId::new(size, family.clone()));
        styles.insert(
            TextStyle::Heading,
            FontId::new(heading_size, family.clone()),
        );
        styles.insert(TextStyle::Small, FontId::new(size * 0.75, family));
        styles.insert(
            TextStyle::Monospace,
            FontId::new(size * 0.92, FontFamily::Monospace),
        );

        let doc = &mut self.docs[self.active];
        let Outline {
            sections,
            link_defs,
        } = outline(&doc.text);
        if let Some(collapse) = set_all {
            doc.collapsed.clear();
            if collapse {
                let keys = sections
                    .iter()
                    .filter(|s| s.level > 0)
                    .map(|s| s.key.clone());
                doc.collapsed.extend(keys);
            }
        }

        // Table of contents: slides in from the right edge of the preview.
        let mut jump = None;
        egui::Panel::right("toc")
            .resizable(true)
            .default_size(200.0)
            .show_collapsible(ui, &mut self.settings.show_toc, |ui| {
                ui.add_space(4.0);
                ui.strong("Contents");
                ui.separator();
                egui::ScrollArea::vertical()
                    .id_salt("toc_scroll")
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        let top = sections.iter().map(|s| s.level).filter(|l| *l > 0).min();
                        let Some(top) = top else {
                            ui.weak("No headings.");
                            return;
                        };
                        for (i, section) in sections.iter().enumerate() {
                            if section.level == 0 {
                                continue;
                            }
                            ui.horizontal(|ui| {
                                ui.add_space((section.level - top) as f32 * 12.0);
                                let entry = egui::Label::new(&section.title)
                                    .selectable(false)
                                    .truncate()
                                    .sense(egui::Sense::click());
                                if ui
                                    .add(entry)
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    jump = Some(i);
                                }
                            });
                        }
                    });
            });
        if let Some(target) = jump {
            // Open the target and every collapsed ancestor so it can be shown.
            let mut level = sections[target].level + 1;
            for section in sections[..=target].iter().rev() {
                if section.level > 0 && section.level < level {
                    doc.collapsed.remove(&section.key);
                    level = section.level;
                }
            }
        }

        // Relative image links resolve against the open file's folder.
        let image_base = doc
            .path
            .as_deref()
            .and_then(Path::parent)
            .map(|dir| format!("file://{}/", dir.display()));
        let cache = &mut self.cache;
        let mut toggled = None;
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt(("preview_scroll", doc.id))
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        // Level of the nearest collapsed heading; deeper ones are hidden.
                        let mut hidden_below: Option<u8> = None;
                        for (i, section) in sections.iter().enumerate() {
                            if section.level > 0 {
                                if hidden_below.is_some_and(|level| section.level > level) {
                                    continue;
                                }
                                let collapsed = doc.collapsed.contains(&section.key);
                                hidden_below = collapsed.then_some(section.level);
                                let row = heading_row(ui, section, collapsed, size, heading_size);
                                if row.clicked() {
                                    toggled = Some(section.key.clone());
                                }
                                if jump == Some(i) {
                                    row.scroll_to_me(Some(egui::Align::TOP));
                                }
                                if collapsed {
                                    continue;
                                }
                            }
                            let body = &doc.text[section.body.clone()];
                            if body.trim().is_empty() {
                                continue;
                            }
                            let mut viewer = CommonMarkViewer::new();
                            if let Some(base) = &image_base {
                                viewer = viewer.default_implicit_uri_scheme(base.clone());
                            }
                            ui.push_id(i, |ui| {
                                if link_defs.is_empty() {
                                    viewer.show(ui, cache, body);
                                } else {
                                    viewer.show(ui, cache, &format!("{body}\n\n{link_defs}"));
                                }
                            });
                        }
                    });
            });
        if let Some(key) = toggled {
            if !doc.collapsed.remove(&key) {
                doc.collapsed.insert(key);
            }
        }
    }

    /// Shown above the editor when the file changed on disk under unsaved edits.
    fn conflict_banner(&mut self, ui: &mut egui::Ui) {
        if !self.doc().conflict {
            return;
        }
        let warn = ui.visuals().warn_fg_color;
        let mut reload = false;
        let mut keep = false;
        egui::Frame::new()
            .fill(warn.gamma_multiply(0.12))
            .inner_margin(6)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(
                        warn,
                        "⚠ This file was changed on disk (for example on another computer) \
                         while you have unsaved edits here.",
                    );
                    reload = ui
                        .button("Reload from Disk")
                        .on_hover_text("Discard your unsaved edits and show the version on disk")
                        .clicked();
                    keep = ui
                        .button("Keep My Version")
                        .on_hover_text("Your next save replaces the version on disk")
                        .clicked();
                });
            });
        if reload {
            self.reload(self.active);
            self.status = "Reloaded from disk.".to_owned();
        } else if keep {
            self.docs[self.active].conflict = false;
            self.status.clear();
        }
    }

    /// The search field above the editor, shown while a search is going on.
    fn find_bar(&mut self, ui: &mut egui::Ui) {
        if !self.find.open {
            return;
        }
        let mut close = false;
        let find = &mut self.find;
        ui.horizontal(|ui| {
            ui.label("Find:");
            let field = ui.add(
                egui::TextEdit::singleline(&mut find.query)
                    .id_salt("find_field")
                    .hint_text("Search in document")
                    .desired_width(240.0),
            );
            if field.changed() {
                find.jump = Some(Jump::Nearest);
            }
            if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                let back = ui.input(|i| i.modifiers.shift);
                find.jump = Some(if back { Jump::Prev } else { Jump::Next });
                field.request_focus();
            }
            if std::mem::take(&mut find.focus) {
                field.request_focus();
                // Select the old query, so typing replaces it.
                let mut state = egui::TextEdit::load_state(ui.ctx(), field.id).unwrap_or_default();
                let end = egui::text::CCursor::new(find.query.chars().count());
                let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), end);
                state.cursor.set_char_range(Some(all));
                state.store(ui.ctx(), field.id);
            }

            let previous = ui.small_button("Previous");
            if previous
                .on_hover_text("Previous match (Cmd+Shift+G)")
                .clicked()
            {
                find.jump = Some(Jump::Prev);
            }
            let next = ui.small_button("Next");
            if next.on_hover_text("Next match (Cmd+G or Enter)").clicked() {
                find.jump = Some(Jump::Next);
            }
            let case = ui.toggle_value(&mut find.match_case, "Aa");
            if case.on_hover_text("Match case").changed() {
                find.jump = Some(Jump::Nearest);
            }

            match (&find.current, find.count) {
                _ if find.query.is_empty() => {}
                (_, 0) => {
                    ui.colored_label(ui.visuals().warn_fg_color, "No matches");
                }
                (Some((index, _)), count) => {
                    ui.weak(format!("{} of {count}", index + 1));
                }
                (None, 1) => {
                    ui.weak("1 match");
                }
                (None, count) => {
                    ui.weak(format!("{count} matches"));
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                close = ui.small_button("×").on_hover_text("Close (Esc)").clicked();
            });
        });
        ui.separator();
        if close {
            let ctx = ui.ctx().clone();
            self.close_find(&ctx);
        }
    }

    fn editor_panel(&mut self, ui: &mut egui::Ui) {
        self.conflict_banner(ui);
        self.find_bar(ui);
        let font = FontId::new(
            self.settings.editor_size,
            FontFamily::Name(EDITOR_FAMILY.into()),
        );
        let doc = &mut self.docs[self.active];
        let id = doc.id;
        let status = &mut self.status;
        let copied = &mut self.copied_selection;
        let copy_on_select = self.settings.copy_on_select;
        let find = &mut self.find;
        let editor_id = &mut self.editor_id;
        egui::ScrollArea::vertical()
            .id_salt(("editor_scroll", id))
            .auto_shrink(false)
            .show(ui, |ui| {
                // Matches are looked up in the text the layouter is given: that is
                // the text after this frame's edits, so the ranges always fit it.
                let searching = find.open.then(|| (find.query.clone(), find.match_case));
                let current = find.current.as_ref().map(|(_, range)| range.clone());
                let text_color = ui.visuals().widgets.inactive.text_color();
                let layout_font = font.clone();
                let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, wrap_width: f32| {
                    let text = text.as_str();
                    let matches = match &searching {
                        Some((query, match_case)) => find_matches(text, query, *match_case),
                        None => Vec::new(),
                    };
                    let job = editor_layout(
                        text,
                        &layout_font,
                        text_color,
                        wrap_width,
                        &matches,
                        current.as_ref(),
                    );
                    ui.fonts_mut(|fonts| fonts.layout_job(job))
                };
                let output = egui::TextEdit::multiline(&mut doc.text)
                    .id_salt(("editor", id))
                    .font(font)
                    .frame(egui::Frame::NONE)
                    .lock_focus(true)
                    .desired_width(f32::INFINITY)
                    .min_size(ui.available_size())
                    .layouter(&mut layouter)
                    .show(ui);
                let response = &output.response;
                *editor_id = Some(response.id);
                if response.changed() {
                    doc.dirty = true;
                    status.clear();
                }

                if find.open {
                    let matches = find_matches(&doc.text, &find.query, find.match_case);
                    let byte_of = |chars: usize| {
                        let mut indices = doc.text.char_indices();
                        indices.nth(chars).map_or(doc.text.len(), |(byte, _)| byte)
                    };
                    // The text field drops its selection while the search field
                    // has the keyboard, so then the last match is the reference.
                    let selection = match &find.current {
                        Some((_, range)) if !response.has_focus() => range.clone(),
                        _ => output
                            .state
                            .cursor
                            .char_range()
                            .map(|range| range.as_sorted_char_range())
                            .map_or(0..0, |range| byte_of(range.start.0)..byte_of(range.end.0)),
                    };
                    let mut selected = matches.iter().position(|found| *found == selection);
                    if let Some(jump) = find.jump.take()
                        && !matches.is_empty()
                    {
                        let last = matches.len() - 1;
                        let target = match jump {
                            Jump::Nearest => matches
                                .iter()
                                .position(|found| found.start >= selection.start)
                                .unwrap_or(0),
                            Jump::Next => matches
                                .iter()
                                .position(|found| found.start >= selection.end)
                                .unwrap_or(0),
                            Jump::Prev => matches
                                .iter()
                                .rposition(|found| found.start < selection.start)
                                .unwrap_or(last),
                        };
                        let found = &matches[target];
                        let start = doc.text[..found.start].chars().count();
                        let end = start + doc.text[found.clone()].chars().count();
                        let range = egui::text::CCursorRange::two(
                            egui::text::CCursor::new(start),
                            egui::text::CCursor::new(end),
                        );
                        let mut state = output.state.clone();
                        state.cursor.set_char_range(Some(range));
                        state.store(ui.ctx(), response.id);
                        let place = output
                            .galley
                            .pos_from_cursor(egui::text::CCursor::new(start))
                            .translate(output.galley_pos.to_vec2());
                        ui.scroll_to_rect(place, Some(egui::Align::Center));
                        // A match is not a selection the user made: keep it off
                        // the clipboard.
                        *copied = Some((id, start..end));
                        selected = Some(target);
                        ui.ctx().request_repaint();
                    }
                    let current = selected.map(|index| (index, matches[index].clone()));
                    if current != find.current || matches.len() != find.count {
                        find.current = current;
                        find.count = matches.len();
                        ui.ctx().request_repaint();
                    }
                }

                // Copy on select: once the mouse button is up, a new non-empty
                // selection goes straight to the clipboard.
                if !copy_on_select {
                    *copied = None;
                    return;
                }
                let selection = egui::TextEdit::load_state(ui.ctx(), response.id)
                    .and_then(|state| state.cursor.char_range())
                    .filter(|range| !range.is_empty())
                    .map(|range| range.as_sorted_char_range());
                match selection {
                    Some(range) if !ui.input(|i| i.pointer.any_down()) => {
                        let text = egui::TextBuffer::char_range(&doc.text, range.clone());
                        let key = (id, range.start.0..range.end.0);
                        if copied.as_ref() != Some(&key) {
                            ui.ctx().copy_text(text.to_owned());
                            *copied = Some(key);
                        }
                    }
                    Some(_) => {}
                    None => *copied = None,
                }
            });
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.show_settings {
            return;
        }
        let before = self.settings.clone();
        let families = &self.sys.get_or_insert_with(SystemFonts::load).families;
        let settings = &mut self.settings;
        let filter = &mut self.font_filter;
        let mut open = true;
        let mut pick_home = false;

        egui::Window::new("Settings")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                egui::Grid::new("settings_grid")
                    .num_columns(2)
                    .spacing([12.0, 10.0])
                    .show(ui, |ui| {
                        ui.label("Home folder");
                        ui.horizontal(|ui| {
                            match &settings.home_dir {
                                Some(dir) => ui.monospace(dir.display().to_string()),
                                None => ui.weak("not set"),
                            };
                            pick_home = ui.button("Browse…").clicked();
                        });
                        ui.end_row();

                        ui.label("Appearance");
                        ui.horizontal(|ui| {
                            for theme in Theme::ALL {
                                ui.selectable_value(&mut settings.theme, theme, theme.label());
                            }
                        });
                        ui.end_row();

                        ui.label("File list");
                        ui.checkbox(&mut settings.show_all_files, "Show all files and folders")
                            .on_hover_text(
                                "Off: only Markdown and text files, and the folders containing them.",
                            );
                        ui.end_row();

                        ui.label("Editor");
                        ui.checkbox(&mut settings.copy_on_select, "Copy selected text automatically")
                            .on_hover_text(
                                "Selecting text in the editor puts it on the clipboard.",
                            );
                        ui.end_row();

                        ui.label("Editor font");
                        font_row(
                            ui,
                            "editor_font",
                            &mut settings.editor_font,
                            &mut settings.editor_size,
                            families,
                            filter,
                        );
                        ui.end_row();

                        ui.label("Preview font");
                        font_row(
                            ui,
                            "preview_font",
                            &mut settings.preview_font,
                            &mut settings.preview_size,
                            families,
                            filter,
                        );
                        ui.end_row();
                    });
            });

        self.show_settings = open;
        self.settings_changed(ctx, &before);
        if pick_home {
            self.pick_home(ctx);
        }
    }

    fn unsaved_modal(&mut self, ctx: &egui::Context) {
        let Some(action) = self.pending.clone() else {
            return;
        };
        let (message, save_label, discard_label) = match &action {
            Action::CloseTab(id) => match self.docs.iter().find(|d| d.id == *id) {
                Some(doc) => (
                    format!("Do you want to save the changes to “{}”?", doc.name()),
                    "Save",
                    "Discard",
                ),
                None => {
                    self.pending = None;
                    return;
                }
            },
            Action::Quit => {
                let names: Vec<String> = self
                    .docs
                    .iter()
                    .filter(|d| d.dirty)
                    .map(|d| format!("• {}", d.name()))
                    .collect();
                (
                    format!(
                        "These documents have unsaved changes:\n{}",
                        names.join("\n")
                    ),
                    "Save All",
                    "Discard All",
                )
            }
        };
        let mut choice = None;
        egui::Modal::new(egui::Id::unique("unsaved_modal")).show(ctx, |ui| {
            ui.heading("Unsaved Changes");
            ui.label(message);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button(save_label).clicked() {
                    choice = Some(true);
                }
                if ui.button(discard_label).clicked() {
                    choice = Some(false);
                }
                if ui.button("Cancel").clicked() {
                    self.pending = None;
                }
            });
        });
        match choice {
            Some(true) if !self.save_for(&action) => {} // save cancelled: keep asking
            Some(_) => {
                self.pending = None;
                self.perform(ctx, action);
            }
            None => {}
        }
    }
}

/// Panel header with a title, optional extra buttons and a close button on the right.
/// Returns `true` if close was clicked.
fn panel_header(
    ui: &mut egui::Ui,
    title: &str,
    close_hint: &str,
    extra: impl FnOnce(&mut egui::Ui),
) -> bool {
    let mut close = false;
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.strong(title);
        extra(ui);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            close = ui.small_button("×").on_hover_text(close_hint).clicked();
        });
    });
    ui.separator();
    close
}

/// A section heading in the preview: an arrow and the title, clickable to fold or
/// unfold the section. Sized like the Markdown viewer sizes its own headings.
fn heading_row(
    ui: &mut egui::Ui,
    section: &Section,
    collapsed: bool,
    body_size: f32,
    heading_size: f32,
) -> egui::Response {
    let (factor, strong) = match section.level {
        1 => (1.0, true),
        2 => (0.835, true),
        3 => (0.668, true),
        4 => (0.501, true),
        5 => (0.334, false),
        _ => (0.167, false),
    };
    let size = body_size + (heading_size - body_size) * factor;
    ui.add_space(size * 0.5);
    let row = ui
        .horizontal(|ui| {
            // The same triangle egui draws for its own collapsible headers.
            let (_, arrow) =
                ui.allocate_exact_size(egui::Vec2::splat(body_size), egui::Sense::click());
            let openness = if collapsed { 0.0 } else { 1.0 };
            egui::collapsing_header::paint_default_icon(ui, openness, &arrow);
            let mut title = egui::RichText::new(&section.title).size(size);
            if strong {
                title = title.strong();
            }
            let title = egui::Label::new(title)
                .selectable(false)
                .wrap()
                .sense(egui::Sense::click());
            arrow | ui.add(title)
        })
        .inner
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    ui.add_space(size * 0.2);
    row
}

fn font_row(
    ui: &mut egui::Ui,
    id: &str,
    font: &mut Option<String>,
    size: &mut f32,
    families: &[String],
    filter: &mut String,
) {
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt(id)
            .selected_text(font.as_deref().unwrap_or("Default"))
            .width(240.0)
            .height(320.0)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show_ui(ui, |ui| {
                ui.add(
                    egui::TextEdit::singleline(filter)
                        .hint_text("Search…")
                        .desired_width(f32::INFINITY),
                );
                if ui.selectable_label(font.is_none(), "Default").clicked() {
                    *font = None;
                }
                let needle = filter.to_lowercase();
                for family in families
                    .iter()
                    .filter(|f| f.to_lowercase().contains(&needle))
                {
                    let selected = font.as_deref() == Some(family.as_str());
                    if ui.selectable_label(selected, family).clicked() {
                        *font = Some(family.clone());
                    }
                }
            });
        ui.add(
            egui::DragValue::new(size)
                .range(FONT_SIZE_RANGE.0..=FONT_SIZE_RANGE.1)
                .speed(0.25)
                .suffix(" pt"),
        );
    });
}

impl eframe::App for App {
    /// Runs before every frame and also while the window is hidden, so a file
    /// opened from Finder is picked up even when the window is minimised.
    #[cfg(target_os = "macos")]
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let paths = finder_open::take();
        if paths.is_empty() {
            return;
        }
        for path in paths {
            self.open(&path);
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let before = self.settings.clone();

        let dirty = self.docs.iter().any(|d| d.dirty);
        if ctx.input(|i| i.viewport().close_requested()) && dirty && !self.allow_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.pending = Some(Action::Quit);
        }
        self.check_all_disks(&ctx);
        #[cfg(target_os = "macos")]
        {
            let dark = ctx.theme() == egui::Theme::Dark;
            if self.dock_dark != Some(dark) {
                dock_icon::set(dark);
                self.dock_dark = Some(dark);
            }
        }
        if self.pending.is_none() {
            self.shortcuts(&ctx);
        }

        if !self.native_menu_frame(&ctx) {
            egui::Panel::top("menu").show(ui, |ui| self.menu_bar(ui));
        }
        egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui));
        if self.settings.show_files {
            egui::Panel::left("files")
                .resizable(true)
                .default_size(220.0)
                .max_size((ui.available_width() * 0.35).max(140.0))
                .show(ui, |ui| self.file_panel(ui));
        }
        egui::Panel::top("tabs").show(ui, |ui| self.tab_bar(ui));
        if self.settings.show_preview {
            egui::Panel::right("preview")
                .resizable(true)
                .default_size(ui.available_width() / 2.0)
                .max_size((ui.available_width() - MIN_EDITOR_WIDTH).max(140.0))
                .show(ui, |ui| self.preview_panel(ui));
        }
        egui::CentralPanel::default().show(ui, |ui| self.editor_panel(ui));

        self.settings_window(&ctx);
        self.unsaved_modal(&ctx);
        self.sync_session();
        self.settings_changed(&ctx, &before);

        let title = format!(
            "{}{} — TinyEditor",
            self.doc().name(),
            if self.doc().dirty { " •" } else { "" }
        );
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("TinyEditor")
            .with_inner_size([1100.0, 720.0])
            .with_min_inner_size([520.0, 320.0]),
        ..Default::default()
    };
    let creator: eframe::AppCreator<'_> = Box::new(|cc| Ok(Box::new(App::new(cc))));
    run(options, creator)
}

#[cfg(not(target_os = "macos"))]
fn run(options: eframe::NativeOptions, creator: eframe::AppCreator<'_>) -> eframe::Result {
    eframe::run_native("TinyEditor", options, creator)
}

/// On macOS the event loop is built here rather than by eframe, because the Finder
/// hook has to go in after the loop exists and before it starts running.
#[cfg(target_os = "macos")]
fn run(options: eframe::NativeOptions, creator: eframe::AppCreator<'_>) -> eframe::Result {
    use winit::platform::macos::EventLoopBuilderExtMacOS as _;

    let mut builder = winit::event_loop::EventLoop::<eframe::UserEvent>::with_user_event();
    // The default macOS menu's Cmd+Q would quit without asking; disable it so
    // Cmd+Q reaches us and goes through the unsaved-changes prompt.
    builder.with_default_menu(false);
    let event_loop = builder.build()?;
    if !finder_open::install() {
        eprintln!("cannot receive files from Finder: winit's app delegate was not found");
    }
    let mut app = eframe::create_native("TinyEditor", options, creator, &event_loop);
    event_loop.run_app(&mut app)?;
    Ok(())
}
