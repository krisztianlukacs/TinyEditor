#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::{
    self, FontData, FontDefinitions, FontFamily, FontId, Key, KeyboardShortcut, Modifiers,
    TextStyle,
};
use egui_commonmark::{CommonMarkCache, CommonMarkScrollOptions, CommonMarkViewer};
use serde::{Deserialize, Serialize};

const EDITOR_FAMILY: &str = "editor";
const PREVIEW_FAMILY: &str = "preview";
const EXTENSIONS: [&str; 3] = ["md", "markdown", "txt"];
const MAX_TREE_DEPTH: usize = 4;
const MAX_TREE_ENTRIES: usize = 3000;
const MIN_EDITOR_WIDTH: f32 = 260.0;

// ------------------------------------------------------------------- settings

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
struct Settings {
    home_dir: Option<PathBuf>,
    editor_font: Option<String>,
    editor_size: f32,
    preview_font: Option<String>,
    preview_size: f32,
    show_preview: bool,
    show_files: bool,
    /// List every file and folder instead of only markdown/text files.
    show_all_files: bool,
    /// Folders the user has collapsed in the file list.
    collapsed_dirs: BTreeSet<PathBuf>,
    /// Files open in tabs, restored on the next launch.
    open_files: Vec<PathBuf>,
    active_file: Option<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            home_dir: None,
            editor_font: None,
            editor_size: 15.0,
            preview_font: None,
            preview_size: 15.0,
            show_preview: true,
            show_files: true,
            show_all_files: false,
            collapsed_dirs: BTreeSet::new(),
            open_files: Vec::new(),
            active_file: None,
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
        self.db
            .with_face_data(id, |bytes, index| {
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
        (PREVIEW_FAMILY, &settings.preview_font, FontFamily::Proportional),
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

#[derive(Default)]
struct Document {
    /// Unique per tab; keeps cursor, undo and scroll state separate.
    id: u64,
    path: Option<PathBuf>,
    text: String,
    dirty: bool,
    bom: bool,
    crlf: bool,
}

impl Document {
    fn load(path: &Path) -> Result<Self, String> {
        let bytes = fs::read(path).map_err(|e| format!("Cannot read: {e}"))?;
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
            text: if crlf { text.replace("\r\n", "\n") } else { text },
            dirty: false,
            bom,
            crlf,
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
        fs::write(path, out).map_err(|e| format!("Cannot save: {e}"))?;
        self.path = Some(path.to_owned());
        self.dirty = false;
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
                out.push(Entry { path, name, depth, is_dir });
                out.extend(children);
            }
        } else {
            *budget -= 1;
            out.push(Entry { path, name, depth, is_dir });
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
        assert_eq!(everything, ["new-empty", "notes", "a.md", "photos", "b.png"]);
    }
}

// ------------------------------------------------------------------------ app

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
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let settings = Settings::load();
        let sys = (settings.editor_font.is_some() || settings.preview_font.is_some())
            .then(SystemFonts::load);
        apply_fonts(&cc.egui_ctx, &settings, sys.as_ref());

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
        };
        app.rescan();
        for path in app.settings.open_files.clone() {
            if path.is_file() {
                app.open(&path);
            }
        }
        app.status.clear();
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
        match self.docs.iter().position(|d| d.path.as_deref() == Some(path)) {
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
        if self.settings.home_dir != before.home_dir
            || self.settings.show_all_files != before.show_all_files
        {
            self.rescan();
        }
        if let Err(e) = self.settings.save() {
            self.status = format!("Cannot save settings: {e}");
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        let hit = |mods: Modifiers, key: Key| {
            ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(mods, key)))
        };
        if hit(Modifiers::COMMAND | Modifiers::SHIFT, Key::S) {
            self.save(true);
        } else if hit(Modifiers::COMMAND, Key::S) {
            self.save(false);
        } else if hit(Modifiers::COMMAND, Key::O) {
            self.open_dialog();
        } else if hit(Modifiers::COMMAND, Key::N) {
            self.add_doc(Document::default());
        } else if hit(Modifiers::COMMAND, Key::W) {
            self.request(ctx, Action::CloseTab(self.doc().id));
        } else if hit(Modifiers::CTRL | Modifiers::SHIFT, Key::Tab)
            || hit(Modifiers::COMMAND | Modifiers::SHIFT, Key::OpenBracket)
        {
            self.switch_tab(-1);
        } else if hit(Modifiers::CTRL, Key::Tab)
            || hit(Modifiers::COMMAND | Modifiers::SHIFT, Key::CloseBracket)
        {
            self.switch_tab(1);
        } else if hit(Modifiers::COMMAND, Key::B) {
            self.settings.show_files = !self.settings.show_files;
        } else if hit(Modifiers::COMMAND, Key::P) {
            self.settings.show_preview = !self.settings.show_preview;
        } else if hit(Modifiers::COMMAND, Key::Comma) {
            self.show_settings = !self.show_settings;
        } else if hit(Modifiers::COMMAND, Key::Q) {
            self.request(ctx, Action::Quit);
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button("New").clicked() {
                self.add_doc(Document::default());
            }
            if ui.button("Open…").clicked() {
                self.open_dialog();
            }
            if ui.button("Save").clicked() {
                self.save(false);
            }
            if ui.button("Save As…").clicked() {
                self.save(true);
            }
            ui.separator();
            ui.checkbox(&mut self.settings.show_files, "Files")
                .on_hover_text("Toggle file list (Cmd+B)");
            ui.checkbox(&mut self.settings.show_preview, "Preview")
                .on_hover_text("Toggle preview (Cmd+P)");
            ui.separator();
            ui.toggle_value(&mut self.show_settings, "Settings");
        });
    }

    fn tab_bar(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let mut activate = None;
        let mut close = None;
        let mut new_tab = false;
        egui::ScrollArea::horizontal().id_salt("tabs").show(ui, |ui| {
            ui.horizontal(|ui| {
                for (i, doc) in self.docs.iter().enumerate() {
                    ui.push_id(doc.id, |ui| {
                        let mark = if doc.dirty { " •" } else { "" };
                        let mut tab =
                            ui.selectable_label(i == self.active, format!("{}{mark}", doc.name()));
                        if let Some(path) = &doc.path {
                            tab = tab.on_hover_text(path.display().to_string());
                        }
                        if tab.clicked() {
                            activate = Some(i);
                        }
                        let close_button = ui.small_button("✕").on_hover_text("Close tab (Cmd+W)");
                        if close_button.clicked() || tab.middle_clicked() {
                            close = Some(doc.id);
                        }
                    });
                    ui.separator();
                }
                new_tab = ui.small_button("+").on_hover_text("New tab (Cmd+N)").clicked();
            });
        });
        if let Some(i) = activate {
            self.active = i;
        }
        if let Some(id) = close {
            self.request(&ctx, Action::CloseTab(id));
        }
        if new_tab {
            self.add_doc(Document::default());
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
            let clear_width = if self.file_filter.is_empty() { 0.0 } else { 24.0 };
            ui.add(
                egui::TextEdit::singleline(&mut self.file_filter)
                    .hint_text("Filter files…")
                    .desired_width(ui.available_width() - clear_width),
            );
            if !self.file_filter.is_empty()
                && ui.small_button("✕").on_hover_text("Clear filter").clicked()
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
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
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
        if panel_header(ui, "Preview", "Hide preview (Cmd+P)", |_| {}) {
            self.settings.show_preview = false;
        }
        let size = self.settings.preview_size;
        let family = FontFamily::Name(PREVIEW_FAMILY.into());
        let styles = &mut ui.style_mut().text_styles;
        styles.insert(TextStyle::Body, FontId::new(size, family.clone()));
        styles.insert(TextStyle::Heading, FontId::new(size * 1.5, family.clone()));
        styles.insert(TextStyle::Small, FontId::new(size * 0.75, family));
        styles.insert(
            TextStyle::Monospace,
            FontId::new(size * 0.92, FontFamily::Monospace),
        );

        // Relative image links resolve against the open file's folder.
        let doc = &self.docs[self.active];
        let mut viewer = CommonMarkViewer::new();
        if let Some(dir) = doc.path.as_deref().and_then(Path::parent) {
            viewer = viewer.default_implicit_uri_scheme(format!("file://{}/", dir.display()));
        }
        viewer.show_scrollable(
            egui::Id::unique(("preview_scroll", doc.id)),
            ui,
            &mut self.cache,
            &CommonMarkScrollOptions::default(),
            &doc.text,
        );
    }

    fn editor_panel(&mut self, ui: &mut egui::Ui) {
        let font = FontId::new(
            self.settings.editor_size,
            FontFamily::Name(EDITOR_FAMILY.into()),
        );
        let doc = &mut self.docs[self.active];
        let id = doc.id;
        let status = &mut self.status;
        egui::ScrollArea::vertical()
            .id_salt(("editor_scroll", id))
            .auto_shrink(false)
            .show(ui, |ui| {
                let edit = egui::TextEdit::multiline(&mut doc.text)
                    .id_salt(("editor", id))
                    .font(font)
                    .frame(egui::Frame::NONE)
                    .lock_focus(true)
                    .desired_width(f32::INFINITY);
                if ui.add_sized(ui.available_size(), edit).changed() {
                    doc.dirty = true;
                    status.clear();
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

                        ui.label("File list");
                        ui.checkbox(&mut settings.show_all_files, "Show all files and folders")
                            .on_hover_text(
                                "Off: only Markdown and text files, and the folders containing them.",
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
                    format!("These documents have unsaved changes:\n{}", names.join("\n")),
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
            close = ui.small_button("✕").on_hover_text(close_hint).clicked();
        });
    });
    ui.separator();
    close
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
                .range(8.0..=48.0)
                .speed(0.25)
                .suffix(" pt"),
        );
    });
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let before = self.settings.clone();

        let dirty = self.docs.iter().any(|d| d.dirty);
        if ctx.input(|i| i.viewport().close_requested()) && dirty && !self.allow_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.pending = Some(Action::Quit);
        }
        if self.pending.is_none() {
            self.shortcuts(&ctx);
        }

        egui::Panel::top("toolbar").show(ui, |ui| {
            ui.add_space(4.0);
            self.toolbar(ui);
            ui.add_space(4.0);
        });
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
        // The default macOS menu's Cmd+Q would quit without asking; disable it so
        // Cmd+Q reaches us and goes through the unsaved-changes prompt.
        #[cfg(target_os = "macos")]
        event_loop_builder: Some(Box::new(|builder| {
            use winit::platform::macos::EventLoopBuilderExtMacOS as _;
            builder.with_default_menu(false);
        })),
        ..Default::default()
    };
    eframe::run_native(
        "TinyEditor",
        options,
        Box::new(|cc| Ok(Box::new(App::new(cc)))),
    )
}
