//! Window shell: collapsible sidebar, card grid per section, item panel.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use ayn_core::{Bookmark, Item, Kind, Note, Prompt, Record, Snippet, SnippetFile};
use gpui_kit::base::motion::transition;
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme, Icon, Selectable, Theme, ThemeMode, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use uuid::Uuid;

use crate::editor::{EditorEvent, ItemEditor};
use crate::net::{self, SyncConfig, SyncReport};
use crate::keys;
use crate::preview::{self, Previews};
use crate::quicknote::{self, QuickNote};
use crate::store::Store;
use crate::system;
use crate::update;
use crate::{
    Back, FocusSearch, NewItem, ShowLinks, ShowNotes, ShowPrompts, ShowSnippets, SyncNow,
    ToggleSidebar, ToggleTheme, favicon, ui,
};
use crate::ui::IconName;

/// App version, from the workspace `Cargo.toml` (see CHANGELOG.md).
const VERSION: &str = env!("CARGO_PKG_VERSION");

const SYNC_EVERY: Duration = Duration::from_secs(60);

const KINDS: [(Kind, &str, &str, IconName); 4] = [
    (Kind::Note, "Notes", "notes", IconName::NotebookPen),
    (Kind::Bookmark, "Links", "links", IconName::Bookmark),
    (Kind::Snippet, "Snippets", "snippets", IconName::CodeXml),
    (Kind::Prompt, "Prompts", "prompts", IconName::MessageSquareText),
];

fn label(kind: Kind) -> &'static str {
    KINDS.iter().find(|k| k.0 == kind).map(|k| k.1).unwrap_or("")
}

/// What the pointer is over; drives hover transitions.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Hover {
    Card(Uuid),
    Nav(Kind),
    Action(&'static str),
}

/// Result of the GitHub Releases check.
enum UpdateState {
    Idle,
    Checking,
    UpToDate,
    Available(update::Available),
    Failed(SharedString),
}

enum SyncState {
    Off,
    Running,
    Done(Instant, SyncReport),
    Failed(SharedString),
}

pub struct AppView {
    store: Store,
    sync: Option<SyncConfig>,
    sync_state: SyncState,
    kind: Kind,
    records: Vec<Record>,
    /// Tag picked in the sidebar: the list then shows every kind with it.
    tag: Option<String>,
    /// Every tag on a live record, for the sidebar.
    all_tags: Vec<String>,
    icons: HashMap<Uuid, PathBuf>,
    search: Entity<InputState>,
    selected: Option<Uuid>,
    editor: Option<Entity<ItemEditor>>,
    /// The card grid's scroll area; previews hide when their card is partly out of it.
    grid_scroll: ScrollHandle,
    _preview_listener: Task<()>,
    _preview_creator: Task<()>,
    /// ayn is registered to start at sign-in (Settings).
    start_at_login: bool,
    /// Quick note shortcut on (Settings) and its registration.
    quick_note_on: bool,
    hotkey: Option<system::Hotkey>,
    system_error: Option<SharedString>,
    quick_window: Option<WindowHandle<QuickNote>>,
    quick_saved: async_channel::Sender<()>,
    _system_tasks: Vec<Task<()>>,
    error: Option<SharedString>,
    /// Set when a pull changed the open record; reopened on next render,
    /// where a window is available.
    pending_reopen: Option<Record>,
    sidebar_collapsed: bool,
    /// Settings page is showing instead of a section.
    settings_open: bool,
    /// Keyboard shortcuts on (Settings). Off: they do nothing and their hints hide.
    shortcuts: bool,
    /// Current keys per shortcut id (default or the user's choice).
    keys: HashMap<&'static str, String>,
    /// Shortcut waiting for its new keys (Settings).
    recording: Option<&'static str>,
    key_error: Option<SharedString>,
    /// Outcome of the last "Change folder" in Settings: (text, is error).
    data_dir_note: Option<(SharedString, bool)>,
    hovered: Option<Hover>,
    /// Prompt whose Copy button shows "Copied".
    /// Which copy button just fired: (record, button slot), for its "Copied" state.
    copied: Option<(Uuid, u8)>,
    /// Snippet cards whose code stage is switched to light.
    light_stages: HashSet<Uuid>,
    focus: FocusHandle,
    _editor_sub: Option<Subscription>,
    _subs: Vec<Subscription>,
    _sync_loop: Option<Task<()>>,
    update: UpdateState,
    /// Check GitHub for a newer release at launch (Settings).
    auto_update_check: bool,
    /// Blurred, see-through window (Settings).
    glass: bool,
    /// Keys of the quick note shortcut, spelled like `ctrl-shift-space`.
    quick_keys: String,
    /// Set after the app was updated: show "What's new in vX" once.
    updated_to: Option<String>,
}

impl AppView {
    pub fn new(
        store: Store,
        preview_messages: async_channel::Receiver<(String, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let auto_update_check = store.pref("update_check").as_deref() != Some("off");
        let glass = store.pref("glass").as_deref() == Some("on");
        let quick_keys = store.pref("quick_note_keys").unwrap_or_else(|| system::DEFAULT_QUICK_KEYS.to_owned());
        let quick_note_on = system::SUPPORTED && store.pref("quick_note").as_deref() != Some("off");
        let (hotkey, hotkey_error) = if quick_note_on {
            match system::Hotkey::register(&quick_keys) {
                Ok(h) => (Some(h), None),
                Err(e) => (None, Some(SharedString::from(format!("{e:#}")))),
            }
        } else {
            (None, None)
        };
        let (quick_saved, quick_saved_rx) = async_channel::unbounded::<()>();
        let system_tasks = vec![
            // Global shortcut: each press opens the quick note window.
            cx.spawn(async move |this, cx| {
                let presses = system::presses();
                while presses.recv().await.is_ok() {
                    let alive = this.update(cx, |this, cx| {
                        if this.hotkey.is_some() {
                            this.quick_window =
                                quicknote::open(this.quick_window, this.store.clone(), this.quick_saved.clone(), cx);
                        }
                    });
                    if alive.is_err() {
                        break;
                    }
                }
            }),
            // A quick note was saved: refresh the list if Notes is showing.
            cx.spawn(async move |this, cx| {
                while quick_saved_rx.recv().await.is_ok() {
                    let alive = this.update(cx, |this, cx| {
                        if this.kind == Kind::Note && this.editor.is_none() {
                            this.reload(cx);
                        }
                    });
                    if alive.is_err() {
                        break;
                    }
                }
            }),
        ];
        // First launch of a newer version: remember it and offer release notes.
        let updated_to = match store.pref("last_version") {
            Some(last) if update::is_newer(update::CURRENT, &last) => Some(update::CURRENT.to_owned()),
            _ => None,
        };
        store.set_pref("last_version", update::CURRENT);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let subs = vec![cx.subscribe_in(&search, window, |this, _, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
            let _ = this;
        })];
        let sync = SyncConfig::from_env();
        let focus = cx.focus_handle();
        focus.focus(window, cx);

        let sidebar_collapsed = store.pref("sidebar").as_deref() == Some("collapsed");
        let shortcuts = store.pref("shortcuts").as_deref() != Some("off");
        let store_keys = store.clone();
        let mut this = Self {
            store,
            sync_state: if sync.is_some() { SyncState::Done(Instant::now(), SyncReport::default()) } else { SyncState::Off },
            sync,
            kind: Kind::Note,
            records: Vec::new(),
            tag: None,
            all_tags: Vec::new(),
            icons: HashMap::new(),
            search,
            selected: None,
            editor: None,
            grid_scroll: ScrollHandle::new(),
            // Create queued preview web views when input is quiet, then redraw
            // so their stages place them.
            _preview_creator: {
                let handle = window.window_handle();
                cx.spawn(async move |_, cx| loop {
                    cx.background_executor().timer(Duration::from_millis(50)).await;
                    let alive = cx.update_window(handle, |_, window, cx| {
                        let host = Previews::get(cx).host;
                        if host.borrow_mut().create_pending(window, 3) {
                            window.refresh();
                        }
                    });
                    if alive.is_err() {
                        break;
                    }
                })
            },
            // A detail preview's expand button asks the open editor to fill the panel.
            _preview_listener: cx.spawn(async move |this, cx| {
                while let Ok((key, message)) = preview_messages.recv().await {
                    if let Some(line) = message.strip_prefix("log:") {
                        eprintln!("preview {key}: {line}");
                        continue;
                    }
                    if message != "expand" || !key.starts_with("detail-") {
                        continue;
                    }
                    let alive = this.update(cx, |this, cx| {
                        if let Some(ed) = &this.editor {
                            ed.update(cx, |ed, cx| ed.toggle_preview_expanded(cx));
                        }
                    });
                    if alive.is_err() {
                        break;
                    }
                }
            }),
            error: None,
            pending_reopen: None,
            sidebar_collapsed,
            settings_open: false,
            shortcuts,
            keys: keys::load(&store_keys),
            recording: None,
            key_error: None,
            data_dir_note: None,
            hovered: None,
            copied: None,
            light_stages: HashSet::new(),
            focus,
            _editor_sub: None,
            _subs: subs,
            _sync_loop: None,
            update: UpdateState::Idle,
            start_at_login: system::start_at_login(),
            quick_note_on,
            hotkey,
            system_error: hotkey_error,
            quick_window: None,
            quick_saved,
            _system_tasks: system_tasks,
            auto_update_check,
            glass,
            quick_keys,
            updated_to,
        };
        if glass {
            window.set_background_appearance(WindowBackgroundAppearance::Blurred);
        }
        this.reload(cx);
        this.refresh_library(cx);
        if this.auto_update_check {
            this.check_update(cx);
        }
        if this.sync.is_some() {
            this._sync_loop = Some(cx.spawn(async move |this, cx| loop {
                if this.update(cx, |this, cx| this.start_sync(cx)).is_err() {
                    break;
                }
                cx.background_executor().timer(SYNC_EVERY).await;
            }));
        }
        this
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.all_tags = self.store.all_tags().unwrap_or_default();
        let listed = match &self.tag {
            // A tag spans every kind, newest edit first.
            Some(tag) => KINDS
                .iter()
                .map(|(kind, ..)| self.store.list(*kind))
                .collect::<anyhow::Result<Vec<_>>>()
                .map(|lists| {
                    let mut all: Vec<Record> = lists
                        .into_iter()
                        .flatten()
                        .filter(|r| tags_of(&r.item).iter().any(|t| t.eq_ignore_ascii_case(tag)))
                        .collect();
                    all.sort_by(|a, b| b.hlc.cmp(&a.hlc));
                    all
                }),
            None => self.store.list(self.kind),
        };
        match listed {
            Ok(records) => {
                self.icons = records
                    .iter()
                    .filter_map(|r| match &r.item {
                        Item::Bookmark(Bookmark { favicon: Some(f), .. }) => {
                            favicon::cached(f).map(|p| (r.id, p))
                        }
                        _ => None,
                    })
                    .collect();
                self.records = records;
                self.error = None;
                // Sync can bring new snippets that `@/` imports point at.
                if self.kind == Kind::Snippet || self.tag.is_some() {
                    self.refresh_library(cx);
                }
            }
            Err(e) => self.error = Some(format!("Could not read the local database: {e:#}").into()),
        }
        cx.notify();
    }

    /// Keep the preview library (every saved snippet) current, for `@/` imports.
    fn refresh_library(&mut self, cx: &mut Context<Self>) {
        let snippets = self
            .store
            .list(Kind::Snippet)
            .map(|rs| {
                rs.into_iter()
                    .filter_map(|r| match r.item {
                        Item::Snippet(s) => Some(s),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        *Previews::get(cx).library.borrow_mut() = snippets;
    }

    fn flush_editor(&mut self, cx: &mut Context<Self>) {
        if let Some(ed) = &self.editor {
            ed.update(cx, |ed, cx| ed.save_now(cx));
        }
    }

    /// Switch section. Picking the current section while an item is open
    /// goes back to its grid.
    fn show_kind(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        self.close_detail(cx);
        let was_settings = std::mem::take(&mut self.settings_open);
        let had_tag = self.tag.take().is_some();
        if kind == self.kind && !had_tag {
            if was_settings {
                cx.notify();
            }
            return;
        }
        self.kind = kind;
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
        self.reload(cx);
    }

    /// Sidebar tag: show everything with it. Picking it again goes back.
    fn show_tag(&mut self, tag: String, window: &mut Window, cx: &mut Context<Self>) {
        self.close_detail(cx);
        self.settings_open = false;
        self.tag = if self.tag.as_deref() == Some(tag.as_str()) { None } else { Some(tag) };
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
        self.reload(cx);
    }

    fn close_detail(&mut self, cx: &mut Context<Self>) {
        if self.editor.is_none() {
            return;
        }
        self.flush_editor(cx);
        self.selected = None;
        self.editor = None;
        self._editor_sub = None;
        cx.notify();
    }

    fn select(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected == Some(id) {
            return;
        }
        self.flush_editor(cx);
        let Some(rec) = self.records.iter().find(|r| r.id == id).cloned() else { return };
        self.open_editor(rec, window, cx);
    }

    fn open_editor(&mut self, rec: Record, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.clone();
        self.selected = Some(rec.id);
        let tags = self.store.all_tags().unwrap_or_default();
        let editor = cx.new(|cx| ItemEditor::new(store, rec, tags, window, cx));
        self._editor_sub = Some(cx.subscribe_in(&editor, window, Self::on_editor_event));
        self.editor = Some(editor);
        cx.notify();
    }

    fn on_editor_event(
        &mut self,
        _: &Entity<ItemEditor>,
        ev: &EditorEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            EditorEvent::Saved(rec) => {
                // Move the edited record to the top without re-reading the DB.
                self.records.retain(|r| r.id != rec.id);
                self.records.insert(0, rec.clone());
                if matches!(rec.item, Item::Snippet(_)) {
                    self.refresh_library(cx);
                }
                if let Item::Bookmark(Bookmark { favicon: Some(f), .. }) = &rec.item
                    && let Some(p) = favicon::cached(f)
                {
                    self.icons.insert(rec.id, p);
                }
            }
            EditorEvent::Deleted(id) => {
                self.records.retain(|r| r.id != *id);
                self.refresh_library(cx);
                self.selected = None;
                self.editor = None;
                self._editor_sub = None;
            }
        }
        cx.notify();
    }

    fn new_item(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_editor(cx);
        let item = match self.kind {
            Kind::Note => Item::Note(Note::default()),
            Kind::Bookmark => Item::Bookmark(Bookmark::default()),
            Kind::Snippet => Item::Snippet(Snippet {
                files: vec![SnippetFile::default()],
                ..Default::default()
            }),
            Kind::Prompt => Item::Prompt(Prompt::default()),
        };
        match self.store.save(None, item) {
            Ok(rec) => {
                self.search.update(cx, |s, cx| s.set_value("", window, cx));
                self.records.insert(0, rec.clone());
                self.open_editor(rec, window, cx);
                if let Some(ed) = &self.editor {
                    ed.update(cx, |ed, cx| ed.focus_first(window, cx));
                }
            }
            Err(e) => {
                self.error = Some(format!("Could not create: {e:#}").into());
                cx.notify();
            }
        }
    }

    fn start_sync(&mut self, cx: &mut Context<Self>) {
        let Some(cfg) = self.sync.clone() else { return };
        if matches!(self.sync_state, SyncState::Running) {
            return;
        }
        self.flush_editor(cx);
        self.sync_state = SyncState::Running;
        cx.notify();
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { net::sync_once(&store, &cfg) }).await;
            this.update(cx, |this, cx| this.finish_sync(result, cx)).ok();
        })
        .detach();
    }

    fn finish_sync(&mut self, result: anyhow::Result<SyncReport>, cx: &mut Context<Self>) {
        match result {
            Ok(report) => {
                self.sync_state = SyncState::Done(Instant::now(), report);
                if report.pulled > 0 {
                    self.reload(cx);
                    self.refresh_open_editor(cx);
                }
            }
            Err(e) => self.sync_state = SyncState::Failed(format!("{e:#}").into()),
        }
        cx.notify();
    }

    /// If a pull changed the open record, reopen it so the view shows the
    /// server version.
    fn refresh_open_editor(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected else { return };
        let Some(rec) = self.records.iter().find(|r| r.id == id).cloned() else {
            // Deleted on another device.
            self.selected = None;
            self.editor = None;
            self._editor_sub = None;
            return;
        };
        let stale = self.editor.as_ref().is_some_and(|ed| !ed.read(cx).shows(&rec.item));
        if stale {
            self.pending_reopen = Some(rec);
        }
    }

    fn visible(&self, cx: &App) -> Vec<&Record> {
        let q = self.search.read(cx).value().to_lowercase();
        let q = q.trim();
        self.records.iter().filter(|r| q.is_empty() || haystack(&r.item).contains(q)).collect()
    }
}

/// Rough card height, to balance masonry columns.
fn est_height(item: &Item) -> f32 {
    match item {
        Item::Note(_) => NOTE_CARD_H,
        Item::Bookmark(_) => LINK_CARD_H,
        Item::Snippet(_) => SNIPPET_STAGE_H + 150.,
        Item::Prompt(_) => CARD_H + 60.,
    }
}

fn tags_of(item: &Item) -> &[String] {
    match item {
        Item::Note(n) => &n.tags,
        Item::Bookmark(b) => &b.tags,
        Item::Snippet(s) => &s.tags,
        Item::Prompt(p) => &p.tags,
    }
}

fn haystack(item: &Item) -> String {
    let mut s = match item {
        Item::Note(n) => format!("{} {} {}", n.title, n.body, n.tags.join(" ")),
        Item::Bookmark(b) => format!(
            "{} {} {} {}",
            b.title.as_deref().unwrap_or(""),
            b.url,
            b.note,
            b.tags.join(" ")
        ),
        Item::Snippet(s) => {
            let files: Vec<_> =
                s.files.iter().map(|f| format!("{} {} {}", f.path, f.language, f.content)).collect();
            format!("{} {} {} {}", s.title, s.description, files.join(" "), s.tags.join(" "))
        }
        Item::Prompt(p) => format!("{} {} {} {}", p.title, p.description, p.body, p.tags.join(" ")),
    };
    s.make_ascii_lowercase();
    s
}

/// Second line under the title in the list.
fn subtitle(item: &Item) -> String {
    match item {
        Item::Note(n) => n
            .body
            .lines()
            .map(|l| l.trim().trim_start_matches(['#', '>', '-', '*', ' ']).trim())
            .find(|l| !l.is_empty() && !l.starts_with("```"))
            .unwrap_or("")
            .to_owned(),
        Item::Bookmark(b) => url::Url::parse(&b.url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_owned))
            .unwrap_or_else(|| b.url.clone()),
        Item::Snippet(s) => {
            let langs: Vec<&str> =
                s.files.iter().map(|f| f.language.as_str()).filter(|l| !l.is_empty()).collect();
            match (s.files.len(), langs.first()) {
                (0 | 1, Some(l)) => l.to_string(),
                (n, Some(l)) => format!("{l} · {n} files"),
                (n, None) if n > 1 => format!("{n} files"),
                _ => String::new(),
            }
        }
        Item::Prompt(p) => {
            if !p.description.is_empty() {
                p.description.clone()
            } else {
                p.body.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_owned()
            }
        }
    }
}

/// A snippet as a prompt for an AI coding agent: the code, then what to do with it.
fn snippet_for_ai(sn: &Snippet) -> String {
    let name = if sn.title.trim().is_empty() { "snippet" } else { sn.title.trim() };
    let mut out = format!("Add the \"{name}\" component to my project.\n");
    if !sn.description.trim().is_empty() {
        out.push_str(&format!("\n{}\n", sn.description.trim()));
    }
    for f in &sn.files {
        let lang = if f.language.is_empty() && preview::is_html_file(f) { "html" } else { f.language.as_str() };
        out.push_str(&match f.path.trim() {
            "" => "\nCode:\n".to_owned(),
            path => format!("\nCode for `{path}`:\n"),
        });
        out.push_str(&format!("\n```{lang}\n{}\n```\n", f.content.trim_end()));
    }
    out.push_str(
        "\n1. Read the code above first, then look at my project.\n\
         2. Rebuild the component with what my project already uses (React, Vue, Svelte, SwiftUI or plain HTML). Keep any animation values (springs, durations, easing) exactly as written so it moves the same way.\n\
         3. Use my colors, fonts and corner radius, and write real text for my product in place of the demo text.\n\
         4. If I did not say where it goes, ask me before you add it to a page.\n\
         5. Run the project, check that it works, then tell me in simple words where to see it.\n",
    );
    out
}

fn display_title(item: &Item) -> String {
    match item {
        Item::Bookmark(b) => b.title.clone().filter(|t| !t.is_empty()).unwrap_or_else(|| {
            if b.url.is_empty() { "New link".into() } else { b.url.clone() }
        }),
        other if other.title().is_empty() => "Untitled".into(),
        other => other.title().to_owned(),
    }
}

fn empty_message(kind: Kind) -> &'static str {
    match kind {
        Kind::Note => "No notes yet. Press Ctrl+N to write one.",
        Kind::Bookmark => "No links yet. Press Ctrl+N and paste a URL; the title and icon fill in.",
        Kind::Snippet => "No snippets yet. Press Ctrl+N to save code you reuse.",
        Kind::Prompt => "No prompts yet. Press Ctrl+N. Use {{name}} for the parts you change each time.",
    }
}

/// Card body text: a few lines that tell items apart at a glance.
fn preview(item: &Item) -> String {
    let text = match item {
        Item::Note(n) => n
            .body
            .lines()
            .map(|l| l.trim().trim_start_matches(['#', '>']).trim())
            .filter(|l| !l.is_empty() && !l.starts_with("```") && !l.starts_with("!["))
            .collect::<Vec<_>>()
            .join("\n"),
        Item::Bookmark(b) => b.note.clone(),
        Item::Snippet(s) => s.files.first().map(|f| f.content.clone()).unwrap_or_default(),
        Item::Prompt(p) => p.body.clone(),
    };
    text.chars().take(320).collect()
}

const CARD_MIN_W: f32 = 200.;
/// Prompts grid columns.
const PROMPT_COLS: u16 = 3;
/// Notes grid columns.
const NOTE_COLS: u16 = 3;
/// `recording` value while the quick note shortcut waits for its new keys.
const QUICK_NOTE_RECORDING: &str = "quick-note";
const CARD_H: f32 = 196.;
/// Note cards show more of the text.
const NOTE_CARD_H: f32 = 280.;
/// Link cards: tile row, three description lines, tags and actions.
const LINK_CARD_H: f32 = 220.;
/// Snippet and link cards are wider; snippet stages show this many code lines.
const WIDE_CARD_MIN_W: f32 = 300.;
const SNIPPET_STAGE_H: f32 = 380.;
const SNIPPET_STAGE_LINES: usize = 17;
const SIDEBAR_W: f32 = 248.;
/// Grid and item panel stop widening here; extra window width becomes margin.
const CONTENT_MAX_W: f32 = 1440.;
/// Collapsed sidebar: icon column only.
const SIDEBAR_MIN: f32 = 60.;
/// Below this animated width the labels are hidden, so text never squeezes.
const SIDEBAR_LABELS_AT: f32 = 180.;

impl AppView {
    fn toggle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = if cx.theme().mode.is_dark() { ThemeMode::Light } else { ThemeMode::Dark };
        Theme::change(next, Some(window), cx);
        self.store.set_pref("theme", if next.is_dark() { "dark" } else { "light" });
        cx.notify();
    }

    /// Theme choice from Settings: `None` follows the OS.
    fn set_theme(&mut self, mode: Option<ThemeMode>, window: &mut Window, cx: &mut Context<Self>) {
        match mode {
            Some(m) => Theme::change(m, Some(window), cx),
            None => Theme::sync_system_appearance(Some(window), cx),
        }
        let pref = match mode {
            Some(m) if m.is_dark() => "dark",
            Some(_) => "light",
            None => "system",
        };
        self.store.set_pref("theme", pref);
        cx.notify();
    }

    fn set_glass(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.glass = on;
        window.set_background_appearance(if on { WindowBackgroundAppearance::Blurred } else { WindowBackgroundAppearance::Opaque });
        self.store.set_pref("glass", if on { "on" } else { "off" });
        if !on {
            // Give the window root its solid background back.
            match self.store.pref("theme").as_deref() {
                Some("light") => Theme::change(ThemeMode::Light, Some(window), cx),
                Some("dark") => Theme::change(ThemeMode::Dark, Some(window), cx),
                _ => Theme::sync_system_appearance(Some(window), cx),
            }
        }
        cx.notify();
    }

    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_collapsed = !self.sidebar_collapsed;
        self.store.set_pref("sidebar", if self.sidebar_collapsed { "collapsed" } else { "open" });
        cx.notify();
    }

    fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.close_detail(cx);
        self.settings_open = true;
        cx.notify();
    }

    fn set_shortcuts(&mut self, on: bool, cx: &mut Context<Self>) {
        self.shortcuts = on;
        self.store.set_pref("shortcuts", if on { "on" } else { "off" });
        cx.notify();
    }

    /// Key hint, shown only while shortcuts are on.
    fn hint(&self, id: &str) -> Option<Kbd> {
        self.shortcuts.then(|| ui::kbd(&self.keys[id]))
    }

    /// Shortcuts act only when enabled and not waiting for new keys.
    fn live(&self) -> bool {
        self.shortcuts && self.recording.is_none()
    }

    fn start_recording(&mut self, id: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.recording = Some(id);
        self.key_error = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn set_keys(&mut self, id: &'static str, new: String, cx: &mut Context<Self>) {
        let Some(sc) = keys::find(id) else { return };
        let old = self.keys[id].clone();
        keys::rebind(cx, sc, &old, &new);
        self.store.set_pref(&format!("key.{id}"), &new);
        self.keys.insert(id, new);
        self.recording = None;
        self.key_error = None;
        cx.notify();
    }

    /// While recording, the next key press becomes the shortcut.
    fn record_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let Some(id) = self.recording else { return };
        let m = ev.keystroke.modifiers;
        let plain = !(m.control || m.alt || m.platform || m.function);
        if id == QUICK_NOTE_RECORDING {
            if ev.keystroke.key == "escape" && plain && !m.shift {
                self.recording = None;
                self.system_error = None;
                cx.notify();
            } else if plain || m.function {
                self.system_error = Some("Hold Ctrl, Alt or Cmd together with a key.".into());
                cx.notify();
            } else if !matches!(ev.keystroke.key.as_str(), "shift" | "control" | "alt" | "platform" | "function") {
                self.set_quick_keys(keys::spell(ev), cx);
            }
            return;
        }
        if ev.keystroke.key == "escape" && plain && !m.shift {
            self.recording = None;
            self.key_error = None;
            cx.notify();
            return;
        }
        if plain && id != "back" {
            self.key_error = Some("Hold Ctrl, Alt or Cmd together with a key.".into());
            cx.notify();
            return;
        }
        let new = keys::spell(ev);
        if let Some(other) = keys::SHORTCUTS.iter().find(|s| s.id != id && self.keys[s.id] == new) {
            self.key_error = Some(format!("Already used by “{}”. Pick other keys.", other.label).into());
            cx.notify();
            return;
        }
        self.set_keys(id, new, cx);
    }

    /// Copy a prompt from the grid: variables with a default are filled in, the
    /// rest stay as `{{name}}` for the item view to fill.
    fn copy_prompt(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(Item::Prompt(p)) = self.records.iter().find(|r| r.id == id).map(|r| &r.item) else { return };
        let text = ayn_core::prompt::render(&p.body, &HashMap::new()).unwrap_or_else(|_| p.body.clone());
        self.copy_text(id, 0, text, cx);
    }

    /// Copy `text` and show "Copied" on button `slot` of card `id` for 1.5s.
    fn copy_text(&mut self, id: Uuid, slot: u8, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copied = Some((id, slot));
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(1500)).await;
            this.update(cx, |this, cx| {
                if this.copied == Some((id, slot)) {
                    this.copied = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn check_update(&mut self, cx: &mut Context<Self>) {
        if matches!(self.update, UpdateState::Checking) {
            return;
        }
        self.update = UpdateState::Checking;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { update::check() }).await;
            this.update(cx, |this, cx| {
                this.update = match result {
                    Ok(Some(a)) => UpdateState::Available(a),
                    Ok(None) => UpdateState::UpToDate,
                    Err(e) => UpdateState::Failed(format!("{e:#}").into()),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn set_start_at_login(&mut self, on: bool, cx: &mut Context<Self>) {
        match system::set_start_at_login(on) {
            Ok(()) => {
                self.start_at_login = on;
                self.system_error = None;
            }
            Err(e) => self.system_error = Some(format!("{e:#}").into()),
        }
        cx.notify();
    }

    fn set_quick_note(&mut self, on: bool, cx: &mut Context<Self>) {
        self.store.set_pref("quick_note", if on { "on" } else { "off" });
        self.quick_note_on = on;
        self.system_error = None;
        if on {
            match system::Hotkey::register(&self.quick_keys) {
                Ok(h) => self.hotkey = Some(h),
                Err(e) => {
                    self.hotkey = None;
                    self.system_error = Some(format!("{e:#}").into());
                }
            }
        } else {
            // Dropping the registration releases the shortcut for other apps.
            self.hotkey = None;
        }
        cx.notify();
    }

    /// Use new keys for the quick note shortcut. A failure keeps the old ones.
    fn set_quick_keys(&mut self, new: String, cx: &mut Context<Self>) {
        self.recording = None;
        self.system_error = None;
        // Release the old keys first, so keys that overlap them can register.
        self.hotkey = None;
        match system::Hotkey::register(&new) {
            Ok(h) => {
                self.hotkey = Some(h);
                self.store.set_pref("quick_note_keys", &new);
                self.quick_keys = new;
            }
            Err(e) => {
                self.hotkey = system::Hotkey::register(&self.quick_keys).ok();
                self.system_error = Some(format!("{e:#}").into());
            }
        }
        cx.notify();
    }

    fn set_auto_update_check(&mut self, on: bool, cx: &mut Context<Self>) {
        self.auto_update_check = on;
        self.store.set_pref("update_check", if on { "on" } else { "off" });
        cx.notify();
    }

    fn set_hover(&mut self, target: Hover, on: bool, cx: &mut Context<Self>) {
        if on {
            self.hovered = Some(target);
        } else if self.hovered == Some(target) {
            self.hovered = None;
        }
        cx.notify();
    }

    fn render_card(
        &self,
        rec: &Record,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = rec.id;
        let item = &rec.item;
        let sub = subtitle(item);
        let body = preview(item);
        let mono = matches!(item, Item::Snippet(_) | Item::Prompt(_));
        // A prompt card shows the prompt text only; title, tags and Copy sit under it.
        let is_prompt = matches!(item, Item::Prompt(_));
        let note_tags: Vec<String> = match item {
            Item::Note(n) => n.tags.clone(),
            _ => Vec::new(),
        };
        let hovered = self.hovered == Some(Hover::Card(id));

        // Hover lifts the card 3px and lightens it; both ease in and out.
        let key = id.as_u128() as usize;
        let lift = transition(SharedString::from(format!("card-lift-{key}")), if hovered { -3f32 } else { 0. }, ui::fast(), window, cx);
        let bg = ui::color(
            format!("card-bg-{key}"),
            if hovered { theme.list_hover } else { theme.colors.list },
            ui::fast(),
            window,
            cx,
        );

        let icon = matches!(item, Item::Bookmark(_)).then(|| {
            div().size_4().flex_none().map(|el| match self.icons.get(&id) {
                Some(p) => el.child(img(p.clone()).size_4()),
                None => el.child(div().size_4().rounded_sm().bg(theme.muted)),
            })
        });

        let vars: Vec<String> = match item {
            Item::Prompt(p) => {
                ayn_core::prompt::variables(&p.body).iter().map(|v| v.name.to_owned()).collect()
            }
            _ => Vec::new(),
        };

        v_flex()
            .id(SharedString::from(id.to_string()))
            .relative()
            .top(px(lift))
            .h(px(if matches!(item, Item::Note(_)) { NOTE_CARD_H } else { CARD_H }))
            .p_4()
            .gap_2()
            .overflow_hidden()
            .rounded(px(12.))
            .bg(bg)
            .cursor_pointer()
            .active(|s| s.opacity(0.85))
            .when(!is_prompt, |el| el.child(
                h_flex().gap_2().children(icon).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(display_title(item)),
                ),
            ))
            .when(!sub.is_empty() && !is_prompt && !matches!(item, Item::Note(_)), |el| {
                el.child(div().text_size(ui::text_sm()).text_color(theme.muted_foreground).truncate().child(sub))
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .text_size(ui::text_base())
                    .text_color(theme.muted_foreground)
                    .when(mono, |el| el.font_family(theme.mono_font_family.clone()))
                    .map(|el| if is_prompt {
                        // Prompts are long: wrap the text and cut after whole lines.
                        el.child(div().text_size(rems(0.833)).line_clamp(8).text_ellipsis().child(body.clone()))
                    } else {
                        // One truncated row per line, so the card never shows half a
                        // line.
                        el.children(body.lines().take(if matches!(item, Item::Note(_)) { 7 } else { 4 }).map(|l| div().truncate().child(l.to_owned())))
                    }),
            )
            // Note tags as small chips along the bottom (up to 3), and its date.
            .when(matches!(item, Item::Note(_)), |el| {
                el.child(
                    h_flex()
                        .gap_2()
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_1()
                                .overflow_hidden()
                                .children(note_tags.iter().take(3).map(|t| ui::tag_chip_small(t.clone().into(), theme))),
                        )
                        .child(div().flex_none().text_size(ui::text_sm()).text_color(theme.muted_foreground).child(ui::date(rec.hlc.ms))),
                )
            })
            .when(!vars.is_empty() && !is_prompt, |el| {
                let chips: Vec<String> = vars.iter().map(|v| format!("{{{{{v}}}}}")).collect();
                el.child(
                    div()
                        .text_size(ui::text_sm())
                        .font_family(theme.mono_font_family.clone())
                        .text_color(theme.muted_foreground)
                        .truncate()
                        .child(chips.join(" ")),
                )
            })
            .on_hover(cx.listener(move |this, on: &bool, _, cx| this.set_hover(Hover::Card(id), *on, cx)))
            .on_click(cx.listener(move |this, _, window, cx| this.select(id, window, cx)))
    }

    /// Hover lift and background shared by every card.
    fn card_motion(&self, id: Uuid, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> (f32, Hsla) {
        let hovered = self.hovered == Some(Hover::Card(id));
        let key = id.as_u128() as usize;
        let lift = transition(SharedString::from(format!("card-lift-{key}")), if hovered { -3f32 } else { 0. }, ui::fast(), window, cx);
        let bg = ui::color(
            format!("card-bg-{key}"),
            if hovered { theme.list_hover } else { theme.colors.list },
            ui::fast(),
            window,
            cx,
        );
        (lift, bg)
    }

    /// Link card: favicon tile and title, the page's own description, tags,
    /// and Open / Copy link.
    fn link_card(&self, id: Uuid, ms: u64, b: &Bookmark, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (lift, bg) = self.card_motion(id, theme, window, cx);
        let title = display_title(&Item::Bookmark(b.clone()));
        let host = subtitle(&Item::Bookmark(b.clone()));
        // Page description first; the user's note, then the host, when the
        // page has none.
        let body = b
            .description
            .clone()
            .filter(|d| !d.is_empty())
            .or_else(|| (!b.note.trim().is_empty()).then(|| b.note.clone()))
            .unwrap_or(host);
        let tile = div()
            .size(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(10.))
            .bg(theme.muted)
            .map(|el| match self.icons.get(&id) {
                Some(path) => el.child(img(path.clone()).size(px(24.)).rounded(px(6.))),
                None => el
                    .text_color(theme.muted_foreground)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title.chars().next().unwrap_or('?').to_uppercase().to_string()),
            });
        let url = b.url.clone();
        let link = b.url.clone();
        let copied = self.copied == Some((id, 1));
        v_flex()
            .id(SharedString::from(id.to_string()))
            .relative()
            .top(px(lift))
            .h(px(LINK_CARD_H))
            .p_5()
            .gap_4()
            .overflow_hidden()
            .rounded(px(16.))
            .bg(bg)
            .cursor_pointer()
            .active(|s| s.opacity(0.85))
            .child(
                h_flex()
                    .gap_3()
                    .child(tile)
                    .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(title)),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .text_color(theme.muted_foreground)
                    .line_clamp(3)
                    .text_ellipsis()
                    .child(body),
            )
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .overflow_hidden()
                            .children(b.tags.iter().take(2).map(|t| ui::tag_chip_small(t.clone().into(), theme))),
                    )
                    .child(div().flex_none().text_size(ui::text_sm()).text_color(theme.muted_foreground).child(ui::date(ms)))
                    .child(
                        ui::icon_pill(SharedString::from(format!("open-{id}")))
                            .ghost()
                            .icon(IconName::ExternalLink)
                            .tooltip("Open link")
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.stop_propagation();
                                cx.open_url(url.trim());
                            })),
                    )
                    .child(
                        ui::icon_pill(SharedString::from(format!("copy-link-{id}")))
                            .ghost()
                            .icon(if copied { IconName::Check } else { IconName::Copy })
                            .tooltip("Copy link")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.copy_text(id, 1, link.trim().to_owned(), cx);
                            })),
                    ),
            )
            .on_hover(cx.listener(move |this, on: &bool, _, cx| this.set_hover(Hover::Card(id), *on, cx)))
            .on_click(cx.listener(move |this, _, window, cx| this.select(id, window, cx)))
            .into_any_element()
    }

    /// Snippet card, after designbookmark.com: a code stage (light or dark per
    /// card), title and language under it, then Copy code / Copy for AI.
    fn snippet_card(&self, id: Uuid, ms: u64, sn: &Snippet, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (lift, bg) = self.card_motion(id, theme, window, cx);
        let light = self.light_stages.contains(&id);
        let file = sn.files.first().cloned().unwrap_or_default();
        let title = display_title(&Item::Snippet(sn.clone()));
        let detail = match (file.language.is_empty(), file.path.is_empty()) {
            (false, false) => format!("{} · {}", file.language, file.path),
            (false, true) => file.language.clone(),
            (true, false) => file.path.clone(),
            (true, true) => String::new(),
        };
        // Tags first; with none, the language and path.
        let sub_line = if sn.tags.is_empty() {
            div().truncate().text_size(rems(0.833)).text_color(theme.muted_foreground).child(detail).into_any_element()
        } else {
            h_flex()
                .gap_1()
                .overflow_hidden()
                .children(sn.tags.iter().take(4).map(|t| ui::tag_chip_small(t.clone().into(), theme)))
                .into_any_element()
        };
        let date = ui::date(ms);
        let (stage_bg, stage_fg) = if light {
            (gpui_kit::rgb(0xFFFFFF).into(), gpui_kit::rgb(0x171717).into())
        } else {
            (gpui_kit::rgb(0x0A0A0A).into(), gpui_kit::rgb(0xD4D4D4).into())
        };
        let (stage_bg, stage_fg): (Hsla, Hsla) = (stage_bg, stage_fg);
        let code_lines: Vec<String> = file.content.lines().take(SNIPPET_STAGE_LINES).map(str::to_owned).collect();
        let code = file.content.clone();
        let for_ai = snippet_for_ai(sn);
        let (copied_code, copied_ai) = (self.copied == Some((id, 2)), self.copied == Some((id, 3)));
        // Live React preview where the platform and the snippet allow it.
        let live = (preview::enabled() && preview::is_previewable(sn))
            .then(|| {
                let previews = Previews::get(cx);
                let html = preview::page(sn, &previews.library.borrow(), !light, false, 14.)?;
                Some((html, previews))
            })
            .flatten();

        // Inset action button: 36px, 8px radius, muted text that brightens on hover.
        let action = |slot: &str, icon: IconName, label: &'static str| {
            h_flex()
                .id(SharedString::from(format!("{slot}-{id}")))
                .flex_1()
                .min_w_0()
                .h(px(ui::BTN_H))
                .gap_1p5()
                .justify_center()
                .rounded(px(8.))
                .bg(theme.muted.opacity(0.6))
                .text_size(rems(0.833))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.muted_foreground)
                .cursor_pointer()
                .hover(|s| s.text_color(theme.foreground))
                .active(|s| s.opacity(0.85))
                .child(Icon::new(icon).size(px(14.)))
                .child(div().truncate().child(label))
        };

        v_flex()
            .id(SharedString::from(id.to_string()))
            .relative()
            .top(px(lift))
            .p_2()
            .rounded(px(20.))
            .bg(bg)
            .child(
                // Stage: the code itself, on its own light or dark surface.
                div()
                    .id(SharedString::from(format!("stage-{id}")))
                    .relative()
                    .h(px(SNIPPET_STAGE_H))
                    .p_4()
                    .pr(px(48.))
                    .overflow_hidden()
                    .rounded(px(14.))
                    .bg(stage_bg)
                    .text_color(stage_fg)
                    .font_family(theme.mono_font_family.clone())
                    .text_size(rems(0.833))
                    .cursor_pointer()
                    .children(code_lines.into_iter().map(|l| div().truncate().child(if l.is_empty() { " ".to_owned() } else { l })))
                    // Live preview over the code (the code shows while it loads,
                    // and when the card is partly scrolled out of view).
                    .children(live.map(|(html, previews)| {
                        let key = format!("card-{id}");
                        let grid = self.grid_scroll.clone();
                        canvas(
                            move |bounds, window, _| {
                                let viewport = grid.bounds();
                                let inside = bounds.top() >= viewport.top() && bounds.bottom() <= viewport.bottom();
                                let mut host = previews.host.borrow_mut();
                                if inside {
                                    host.place(&key, &html, bounds, window);
                                } else {
                                    host.hide(&key);
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0()
                    }))
                    .child(
                        div()
                            .id(SharedString::from(format!("stage-theme-{id}")))
                            .absolute()
                            .top_3()
                            .right_3()
                            .size(px(32.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(gpui_kit::rgba(0x7474802E))
                            .text_color(stage_fg)
                            .cursor_pointer()
                            .child(Icon::new(if light { IconName::Moon } else { IconName::Sun }).size(px(16.)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if !this.light_stages.remove(&id) {
                                    this.light_stages.insert(id);
                                }
                                cx.notify();
                            })),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| this.select(id, window, cx))),
            )
            .child(
                // The stage belongs to the live preview (it takes the clicks), so
                // the title row is what opens the snippet.
                h_flex()
                    .id(SharedString::from(format!("snippet-head-{id}")))
                    .items_start()
                    .gap_2()
                    .px_4()
                    .pt_5()
                    .pb_4()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| this.select(id, window, cx)))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_2()
                            .child(div().truncate().font_weight(FontWeight::MEDIUM).child(title))
                            .child(sub_line),
                    )
                    .child(div().flex_none().pt_0p5().text_size(rems(0.833)).text_color(theme.muted_foreground).child(date))
            )
            .child(
                h_flex()
                    .gap_1p5()
                    .child(
                        action("copy-code", if copied_code { IconName::Check } else { IconName::Copy }, if copied_code { "Copied" } else { "Copy code" })
                            .on_click(cx.listener(move |this, _, _, cx| this.copy_text(id, 2, code.clone(), cx))),
                    )
                    .child(
                        action("copy-ai", if copied_ai { IconName::Check } else { IconName::MessageSquareText }, if copied_ai { "Copied" } else { "Copy for AI" })
                            .on_click(cx.listener(move |this, _, _, cx| this.copy_text(id, 3, for_ai.clone(), cx))),
                    ),
            )
            .on_hover(cx.listener(move |this, on: &bool, _, cx| this.set_hover(Hover::Card(id), *on, cx)))
            .into_any_element()
    }

    /// Prompt in the grid: the card, then title and tags under it and Copy on
    /// the right.
    fn prompt_tile(
        &self,
        id: Uuid,
        p: &Prompt,
        card: AnyElement,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let copied = self.copied == Some((id, 0));
        let title = display_title(&Item::Prompt(p.clone()));
        // Title and tags stack tightly; a compact Copy sits beside them.
        v_flex()
            .gap_2()
            .child(card)
            .child(
                h_flex()
                    .items_start()
                    .gap_2()
                    .px_1()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(title))
                            .when(!p.tags.is_empty(), |el| {
                                el.child(
                                    // Wrap rather than clip on narrow cards.
                                    h_flex()
                                        .flex_wrap()
                                        .gap_1()
                                        .children(p.tags.iter().map(|t| ui::tag_chip_small(t.clone().into(), theme))),
                                )
                            }),
                    )
                    .child(
                        ui::pill(SharedString::from(format!("copy-{id}")))
                            .ghost()
                            .h(px(28.))
                            .px_2p5()
                            .text_size(rems(0.833))
                            .icon(if copied { IconName::Check } else { IconName::Copy })
                            .label(if copied { "Copied" } else { "Copy" })
                            .on_click(cx.listener(move |this, _, _, cx| this.copy_prompt(id, cx))),
                    ),
            )
            .into_any_element()
    }

    /// Full-width sidebar action (theme, sync), shaped and animated like the
    /// section rows so the footer reads as part of the same list.
    #[allow(clippy::too_many_arguments)]
    fn sidebar_row(
        &self,
        id: &'static str,
        icon: IconName,
        text: impl Into<SharedString>,
        keys: Option<Kbd>,
        labels: bool,
        active: bool,
        disabled: bool,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let hovered = !disabled && self.hovered == Some(Hover::Action(id));
        let bg = ui::color(
            format!("action-bg-{id}"),
            if active {
                theme.list_active
            } else if hovered {
                theme.sidebar_accent
            } else {
                theme.sidebar_accent.opacity(0.)
            },
            ui::fast(),
            window,
            cx,
        );
        h_flex()
            .id(id)
            .w_full()
            .h(px(ui::BTN_H))
            .gap_3()
            .px(px(12.))
            .rounded(px(999.))
            .overflow_hidden()
            .text_size(ui::text_base())
            .bg(bg)
            .when(disabled, |el| el.opacity(0.5))
            .when(!disabled, |el| el.cursor_pointer().active(|s| s.opacity(0.85)))
            .when(active, |el| el.text_color(theme.foreground))
            .child(Icon::new(if active { icon.filled() } else { icon }))
            .when(labels, |el| el.child(div().flex_1().whitespace_nowrap().child(text.into())).children(keys))
            .on_hover(cx.listener(move |this, on: &bool, _, cx| this.set_hover(Hover::Action(id), *on, cx)))
    }

    /// Tags under the navigation: click one to list everything carrying it.
    fn render_sidebar_tags(&self, labels: bool, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        if !labels || self.all_tags.is_empty() {
            return div().flex_1().into_any_element();
        }
        let mut list = v_flex().gap_1();
        for (ix, tag) in self.all_tags.iter().enumerate() {
            let active = self.tag.as_deref() == Some(tag.as_str()) && !self.settings_open;
            let name = tag.clone();
            list = list.child(
                h_flex()
                    .id(("sidebar-tag", ix))
                    .h(px(32.))
                    .gap_3()
                    .px(px(12.))
                    .rounded(px(999.))
                    .cursor_pointer()
                    .text_size(ui::text_base())
                    .when(active, |el| el.bg(theme.list_active).text_color(theme.foreground))
                    .when(!active, |el| el.text_color(theme.sidebar_foreground).hover(|s| s.bg(theme.sidebar_accent)))
                    .active(|s| s.opacity(0.85))
                    .child(div().size(px(8.)).flex_none().rounded_full().bg(ui::tag_color(tag, theme.mode.is_dark())))
                    .child(div().flex_1().min_w_0().truncate().child(tag.clone()))
                    .on_click(cx.listener(move |this, _, window, cx| this.show_tag(name.clone(), window, cx))),
            );
        }
        v_flex()
            .flex_1()
            .min_h_0()
            .gap_2()
            .pt_4()
            .child(div().px_3().text_size(ui::text_base()).font_weight(FontWeight::SEMIBOLD).text_color(theme.muted_foreground).child("Tags"))
            .child(div().id("sidebar-tags").flex_1().min_h_0().overflow_y_scroll().child(list))
            .into_any_element()
    }

    fn render_sidebar(&self, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let target = if self.sidebar_collapsed { SIDEBAR_MIN } else { SIDEBAR_W };
        let width = transition("sidebar-w", target, ui::medium(), window, cx);
        let labels = width >= SIDEBAR_LABELS_AT;

        let (sync_text, sync_color): (SharedString, Hsla) = match &self.sync_state {
            SyncState::Off => ("Sync off. Set AYN_SERVER and AYN_TOKEN.".into(), theme.muted_foreground),
            SyncState::Running => ("Syncing…".into(), theme.muted_foreground),
            SyncState::Done(at, report) => {
                let secs = at.elapsed().as_secs();
                let when = if secs < 60 { "just now".to_owned() } else { format!("{} min ago", secs / 60) };
                let counts = match (report.pushed, report.pulled) {
                    (0, 0) => String::new(),
                    (p, r) => format!(" · {p} sent, {r} received"),
                };
                (format!("Synced {when}{counts}").into(), theme.muted_foreground)
            }
            SyncState::Failed(e) => (format!("Sync failed: {e}. Local edits are kept.").into(), theme.danger),
        };

        let mut nav = v_flex().gap_2();
        for (ix, (kind, name, keys, icon)) in KINDS.iter().enumerate() {
            let (kind, name, keys, icon) = (*kind, *name, *keys, *icon);
            let active = kind == self.kind && !self.settings_open && self.tag.is_none();
            let hovered = self.hovered == Some(Hover::Nav(kind));
            let transparent = theme.sidebar_accent.opacity(0.);
            let bg = ui::color(
                format!("nav-bg-{ix}"),
                if active {
                    theme.list_active
                } else if hovered {
                    theme.sidebar_accent
                } else {
                    transparent
                },
                ui::fast(),
                window,
                cx,
            );
            nav = nav.child(
                h_flex()
                    .id(name)
                    .h(px(ui::BTN_H))
                    .gap_3()
                    .px(px(12.))
                    .rounded(px(999.))
                    .cursor_pointer()
                    .overflow_hidden()
                    .text_size(ui::text_base())
                    .bg(bg)
                    .text_color(if active { theme.foreground } else { theme.sidebar_foreground })
                    .active(|s| s.opacity(0.85))
                    .child(Icon::new(if active { icon.filled() } else { icon }))
                    .when(labels, |el| {
                        el.child(div().flex_1().whitespace_nowrap().child(name)).children(self.hint(keys))
                    })
                    .on_hover(cx.listener(move |this, on: &bool, _, cx| this.set_hover(Hover::Nav(kind), *on, cx)))
                    .on_click(cx.listener(move |this, _, window, cx| this.show_kind(kind, window, cx))),
            );
        }

        let collapse_icon = if self.sidebar_collapsed { IconName::PanelLeftOpen } else { IconName::PanelLeftClose };
        let header = h_flex()
            .h(px(ui::BTN_H))
            .mb_3()
            // Room for the traffic lights above it.
            .when(cfg!(target_os = "macos"), |el| el.mt(px(28.)))
            .when(labels, |el| {
                el.child(div().flex_1().pl_3().font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().child("Ayn"))
            })
            .child(
                ui::icon_pill("collapse")
                    .ghost()
                    .icon(collapse_icon)
                    .tooltip(if self.sidebar_collapsed { "Expand sidebar" } else { "Collapse sidebar" })
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx))),
            );

        let sync_button = self.sync.is_some().then(|| {
            let failed = matches!(self.sync_state, SyncState::Failed(_));
            self.sidebar_row(
                "sync",
                IconName::RefreshCw,
                if failed { "Retry sync" } else { "Sync now" },
                self.hint("sync"),
                labels,
                false,
                matches!(self.sync_state, SyncState::Running),
                theme,
                window,
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| this.start_sync(cx)))
        });

        let settings_button = self
            .sidebar_row("settings", IconName::Settings, "Settings", None, labels, self.settings_open, false, theme, window, cx)
            .on_click(cx.listener(|this, _, _, cx| this.open_settings(cx)));

        // A newer release: one row that opens its download for this OS.
        let update_button = match &self.update {
            UpdateState::Available(a) => {
                let url = a.url.clone();
                Some(
                    self.sidebar_row("update", IconName::ExternalLink, format!("Update to v{}", a.version), None, labels, true, false, theme, window, cx)
                        .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url))),
                )
            }
            _ => None,
        };
        // After an update: release notes once, until clicked.
        let whats_new = self.updated_to.clone().map(|v| {
            let url = update::notes_url(&v);
            self.sidebar_row("whats-new", IconName::Check, format!("What's new in v{v}"), None, labels, false, false, theme, window, cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.open_url(&url);
                    this.updated_to = None;
                    cx.notify();
                }))
        });

        v_flex()
            .w(px(width))
            .flex_none()
            .h_full()
            .p_3()
            .overflow_hidden()
            .rounded(px(16.))
            .bg(theme.sidebar)
            .child(header)
            .child(nav)
            .child(self.render_sidebar_tags(labels, theme, cx))
            .child(
                v_flex()
                    .gap_2()
                    // Local-only (no server configured) shows no sync line at all;
                    // errors still show.
                    .when(labels && (self.sync.is_some() || self.error.is_some()), |el| {
                        el.child(
                            div()
                                .px_3()
                                .pb_1()
                                .text_size(ui::text_sm())
                                .text_color(self.error.as_ref().map(|_| theme.danger).unwrap_or(sync_color))
                                .child(self.error.clone().unwrap_or(sync_text)),
                        )
                    })
                    .children(whats_new)
                    .children(update_button)
                    .children(sync_button)
                    .child(settings_button),
            )
    }

    fn render_grid(&self, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let visible: Vec<Record> = self.visible(cx).into_iter().cloned().collect();
        let query = self.search.read(cx).value();

        // Columns follow the window: as many cards of at least CARD_MIN_W as fit.
        let side = if self.sidebar_collapsed { SIDEBAR_MIN } else { SIDEBAR_W };
        let main_w = (f32::from(window.viewport_size().width) - side - 12. * 3. - 24. * 2.).min(CONTENT_MAX_W);
        // Snippet and link cards carry more (code stage, description) and need
        // more width than notes.
        let tagged = self.tag.is_some();
        let min_w = if tagged || matches!(self.kind, Kind::Snippet | Kind::Bookmark) { WIDE_CARD_MIN_W } else { CARD_MIN_W };
        let cols = ((main_w + 16.) / (min_w + 16.)).floor().clamp(1., 8.) as u16;
        // Prompts read better wide: always three across.
        let cols = if !tagged && self.kind == Kind::Prompt { PROMPT_COLS } else { cols };
        // Notes are always three across.
        let cols = if !tagged && self.kind == Kind::Note { NOTE_COLS } else { cols };

        // `Styled::h` sets the frame height; `Input::h` would only size
        // multi-line inputs.
        // Clear button replaces the key hint once there is text: 16px icon in a
        // 28px round target, spaced off the field's right edge.
        let has_query = !self.search.read(cx).value().is_empty();
        let clear = div()
            .id("clear-search")
            .ml_2()
            .mr_1()
            .size(px(28.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor_pointer()
            .text_color(theme.muted_foreground)
            .hover(|s| s.bg(theme.muted).text_color(theme.foreground))
            .child(Icon::new(IconName::X).size(px(16.)))
            .on_click(cx.listener(|this, _, window, cx| {
                this.search.update(cx, |s, cx| s.set_value("", window, cx));
                cx.notify();
            }));
        let search_input = Input::new(&self.search)
            .prefix(div().pr_2().child(Icon::new(IconName::Search)))
            .map(|el| {
                if has_query {
                    el.suffix(clear)
                } else {
                    el.when_some(self.hint("search"), |el, k| el.suffix(div().ml_2().child(k)))
                }
            })
            .focus_bordered(false)
            .rounded(px(999.))
            .bg(theme.colors.list)
            .aria_label("Search");
        let search = h_flex()
            .gap_3()
            .child(div().flex_1().child(Styled::h(search_input.px_4(), px(ui::SEARCH_H))))
            .when(!tagged, |el| {
                el.child(
                    ui::pill("new")
                        .primary()
                        .h(px(ui::SEARCH_H))
                        .px_5()
                        .icon(IconName::Plus)
                        .label("New")
                        .children(self.hint("new"))
                        .on_click(cx.listener(|this, _, window, cx| this.new_item(window, cx))),
                )
            });

        let content: AnyElement = if visible.is_empty() {
            let place = match &self.tag {
                Some(t) => format!("#{t}"),
                None => label(self.kind).to_owned(),
            };
            let msg: SharedString = if !self.records.is_empty() {
                format!("Nothing in {place} matches “{}”.", query.trim()).into()
            } else if tagged {
                format!("Nothing is tagged {place} any more.").into()
            } else {
                empty_message(self.kind).into()
            };
            div().pt_6().text_size(ui::text_base()).text_color(theme.muted_foreground).child(msg).into_any_element()
        } else {
            let mut cards = Vec::with_capacity(visible.len());
            for rec in &visible {
                let card = match &rec.item {
                    Item::Bookmark(b) => self.link_card(rec.id, rec.hlc.ms, b, theme, window, cx),
                    Item::Snippet(sn) => self.snippet_card(rec.id, rec.hlc.ms, sn, theme, window, cx),
                    Item::Prompt(p) => {
                        let card = self.render_card(rec, theme, window, cx).into_any_element();
                        self.prompt_tile(rec.id, p, card, theme, cx)
                    }
                    Item::Note(_) => self.render_card(rec, theme, window, cx).into_any_element(),
                };
                cards.push((card, est_height(&rec.item)));
            }
            if tagged {
                // Masonry: each card goes to the shortest column, so mixed
                // kinds pack without gaps.
                let mut columns: Vec<(Vec<AnyElement>, f32)> = (0..cols).map(|_| (Vec::new(), 0.)).collect();
                for (card, h) in cards {
                    let shortest = columns.iter_mut().min_by(|a, b| a.1.total_cmp(&b.1)).expect("at least one column");
                    shortest.0.push(card);
                    shortest.1 += h + 16.;
                }
                h_flex()
                    .items_start()
                    .gap_4()
                    .pt_1()
                    .pb_6()
                    .children(columns.into_iter().map(|(cards, _)| v_flex().flex_1().min_w_0().gap_4().children(cards)))
                    .into_any_element()
            } else {
                // pt leaves room for the hover lift so the top row never clips.
                div().grid().grid_cols(cols).gap_4().pt_1().pb_6().children(cards.into_iter().map(|(c, _)| c)).into_any_element()
            }
        };

        // On wide windows the content stops growing and stays centred.
        let page = v_flex()
            .relative()
            .size_full()
            .max_w(px(CONTENT_MAX_W + 48.))
            .mx_auto()
            .px_6()
            .gap_5()
            .child(div().text_size(ui::text_xl()).font_weight(FontWeight::SEMIBOLD).child(match &self.tag {
                Some(t) => format!("#{t}"),
                None => label(self.kind).to_owned(),
            }))
            .child(search)
            .child(div().id("grid").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.grid_scroll).child(content));
        // Replays when the section changes.
        ui::enter(page, ("grid", self.kind as usize + if tagged { 10 } else { 0 }), cx)
    }

    fn render_detail(&self, editor: Entity<ItemEditor>, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let panel = v_flex()
            .relative()
            .size_full()
            .max_w(px(CONTENT_MAX_W + 48.))
            .mx_auto()
            .px_6()
            .child(
                h_flex().pt_1().child(
                    ui::pill("back")
                        .icon(IconName::ArrowLeft)
                        .label("Back")
                        .children(self.hint("back"))
                        .on_click(cx.listener(|this, _, _, cx| this.close_detail(cx))),
                ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .mt_2()
                    .rounded(px(16.))
                    .overflow_hidden()
                    .bg(theme.colors.list)
                    .child(editor),
            );
        let key = self.selected.map(|id| id.as_u128() as usize).unwrap_or(0);
        ui::enter(panel, ("detail", key), cx)
    }
}

impl AppView {
    /// Ask for a folder; the choice takes effect at the next launch.
    fn pick_data_dir(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Use this folder".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let Some(dir) = paths.into_iter().next() else { return };
            let _ = this.update(cx, |this, cx| {
                this.data_dir_note = Some(match this.store.move_to(&dir) {
                    Ok(true) => (format!("{} already has an Ayn database. Restart Ayn to use it.", dir.display()).into(), false),
                    Ok(false) => (format!("Copied your data to {}. Restart Ayn to use it.", dir.display()).into(), false),
                    Err(e) => (format!("Not changed: {e:#}").into(), true),
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn render_data_card(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let note = self.data_dir_note.clone();
        v_flex()
            .p_5()
            .gap_3()
            .rounded(px(16.))
            .bg(theme.colors.list)
            .child(
                h_flex()
                    .gap_6()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(div().font_weight(FontWeight::SEMIBOLD).child("Data folder"))
                            .child(
                                div()
                                    .text_color(theme.muted_foreground)
                                    .child(SharedString::from(self.store.dir().display().to_string())),
                            ),
                    )
                    .child(
                        ui::pill("change-data-dir")
                            .ghost()
                            .label("Change folder")
                            .on_click(cx.listener(|this, _, _, cx| this.pick_data_dir(cx))),
                    ),
            )
            .when_some(note, |el, (text, is_error)| {
                el.child(div().text_color(if is_error { theme.danger } else { theme.muted_foreground }).child(text))
            })
    }

    fn render_settings(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let toggle = h_flex()
            .gap_6()
            .p_5()
            .rounded(px(16.))
            .bg(theme.colors.list)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Keyboard shortcuts"))
                    .child(div().text_color(theme.muted_foreground).child(
                        "Turn them off if they clash with other apps. Typing in fields is not affected.",
                    )),
            )
            .child(
                div().flex_none().cursor_pointer().child(Switch::new("shortcuts")
                    .checked(self.shortcuts)
                    .accessibility_label("Keyboard shortcuts")
                    .on_click(cx.listener(|this, on: &bool, _, cx| this.set_shortcuts(*on, cx)))),
            );

        // Theme: System follows the OS; the choice is saved per device.
        let saved = self.store.pref("theme");
        let current = match saved.as_deref() {
            Some("light") => 1,
            Some("dark") => 2,
            _ => 0,
        };
        let mut segments = h_flex().p_1().gap_1().rounded(px(999.)).bg(theme.muted);
        for (ix, (label, mode)) in
            [("System", None), ("Light", Some(ThemeMode::Light)), ("Dark", Some(ThemeMode::Dark))].into_iter().enumerate()
        {
            segments = segments.child(
                ui::pill(("theme-mode", ix))
                    .ghost()
                    .label(label)
                    .selected(ix == current)
                    .on_click(cx.listener(move |this, _, window, cx| this.set_theme(mode, window, cx))),
            );
        }
        let glass = h_flex()
            .gap_6()
            .p_5()
            .rounded(px(16.))
            .bg(theme.colors.list)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Glass window"))
                    .child(div().text_color(theme.muted_foreground).child("A see-through window that blurs what is behind it.")),
            )
            .child(
                div().flex_none().cursor_pointer().child(Switch::new("glass")
                    .checked(self.glass)
                    .accessibility_label("Glass window")
                    .on_click(cx.listener(|this, on: &bool, window, cx| this.set_glass(*on, window, cx)))),
            );
        let appearance = h_flex()
            .gap_6()
            .p_5()
            .rounded(px(16.))
            .bg(theme.colors.list)
            .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child("Theme"))
            .child(segments);

        let mut list = v_flex().p_2().rounded(px(16.)).bg(theme.colors.list);
        for sc in keys::SHORTCUTS.iter() {
            let id = sc.id;
            let recording = self.recording == Some(id);
            let changed = self.keys[id] != sc.default;
            list = list.child(
                h_flex()
                    .h(px(52.))
                    .px_3()
                    .gap_3()
                    .child(div().flex_1().min_w_0().child(sc.label))
                    .child(if recording {
                        div()
                            .text_color(theme.muted_foreground)
                            .child("Press the new keys, Esc cancels")
                            .into_any_element()
                    } else {
                        ui::kbd(&self.keys[id]).into_any_element()
                    })
                    .when(changed && !recording, |el| {
                        el.child(
                            ui::pill(("reset-key", sc.id.len() + id.as_ptr() as usize))
                                .ghost()
                                .label("Reset")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(sc) = keys::find(id) {
                                        this.set_keys(id, sc.default.to_owned(), cx);
                                    }
                                })),
                        )
                    })
                    .child(
                        ui::pill(("change-key", id.as_ptr() as usize))
                            .ghost()
                            .label(if recording { "Cancel" } else { "Change" })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if this.recording == Some(id) {
                                    this.recording = None;
                                    this.key_error = None;
                                    cx.notify();
                                } else {
                                    this.start_recording(id, window, cx);
                                }
                            })),
                    ),
            );
        }

        let page = v_flex()
            .relative()
            .size_full()
            .max_w(px(CONTENT_MAX_W + 48.))
            .mx_auto()
            .px_6()
            .gap_5()
            .child(div().text_size(ui::text_xl()).font_weight(FontWeight::SEMIBOLD).child("Settings"))
            .child(
                div().id("settings-scroll").flex_1().min_h_0().overflow_y_scroll().child(
                    v_flex()
                        .max_w(px(720.))
                        .gap_3()
                        .pb_6()
                        .child(appearance)
                        .child(glass)
                        .child(toggle)
                        .child(self.render_data_card(theme, cx))
                        // The shortcut list only matters while shortcuts are on.
                        .when(self.shortcuts, |el| el.child(list))
                        .when_some(self.key_error.clone(), |el, e| {
                            el.child(div().px_2().text_color(theme.danger).child(e))
                        })
                        .when(system::SUPPORTED, |el| el.child(self.render_system_card(theme, cx)))
                        .child(self.render_version_card(theme, cx)),
                ),
            );
        ui::enter(page, "settings", cx)
    }
}

impl AppView {
    /// Start at sign-in and the quick note shortcut (Windows and macOS).
    fn render_system_card(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let row = |title: &'static str, detail: String| {
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                .child(div().text_color(theme.muted_foreground).child(detail))
        };
        v_flex()
            .p_5()
            .gap_5()
            .rounded(px(16.))
            .bg(theme.colors.list)
            .child(
                h_flex()
                    .gap_6()
                    .child(row("Open Ayn when you sign in", "Starts Ayn with your computer.".into()))
                    .child(
                        div().cursor_pointer().child(
                            Switch::new("start-at-login")
                                .checked(self.start_at_login)
                                .accessibility_label("Open Ayn when you sign in")
                                .on_click(cx.listener(|this, on: &bool, _, cx| this.set_start_at_login(*on, cx))),
                        ),
                    ),
            )
            .child(
                h_flex()
                    .gap_6()
                    .child(row(
                        "Quick note shortcut",
                        "Press the shortcut anywhere to write a note in a small window while Ayn is running.".into(),
                    ))
                    .when(self.quick_note_on, |el| {
                        let recording = self.recording == Some(QUICK_NOTE_RECORDING);
                        el.child(if recording {
                            div().text_color(theme.muted_foreground).child("Press the new keys, Esc cancels").into_any_element()
                        } else {
                            ui::kbd(&self.quick_keys).into_any_element()
                        })
                        .child(
                            ui::pill("change-quick-keys")
                                .ghost()
                                .label(if recording { "Cancel" } else { "Change" })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if this.recording == Some(QUICK_NOTE_RECORDING) {
                                        this.recording = None;
                                        this.system_error = None;
                                        cx.notify();
                                    } else {
                                        this.start_recording(QUICK_NOTE_RECORDING, window, cx);
                                    }
                                })),
                        )
                    })
                    .child(
                        div().cursor_pointer().child(
                            Switch::new("quick-note")
                                .checked(self.quick_note_on)
                                .accessibility_label("Quick note shortcut")
                                .on_click(cx.listener(|this, on: &bool, _, cx| this.set_quick_note(*on, cx))),
                        ),
                    ),
            )
            .when_some(self.system_error.clone(), |el, e| el.child(div().text_color(theme.danger).child(e)))
    }

    /// Version, update status, Check now and the automatic-check switch.
    fn render_version_card(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let (status, color): (SharedString, Hsla) = match &self.update {
            UpdateState::Idle => ("Not checked yet".into(), theme.muted_foreground),
            UpdateState::Checking => ("Checking GitHub Releases…".into(), theme.muted_foreground),
            UpdateState::UpToDate => ("You have the latest version".into(), theme.muted_foreground),
            UpdateState::Available(a) => (format!("Version {} is available", a.version).into(), theme.foreground),
            UpdateState::Failed(e) => (format!("Could not check: {e}").into(), theme.danger),
        };
        let available = match &self.update {
            UpdateState::Available(a) => Some(a.url.clone()),
            _ => None,
        };
        v_flex()
            .p_5()
            .gap_4()
            .rounded(px(16.))
            .bg(theme.colors.list)
            .child(
                h_flex()
                    .gap_4()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("Ayn {VERSION}")))
                            .child(div().text_color(color).child(status)),
                    )
                    .map(|el| match available {
                        Some(url) => el.child(
                            ui::pill("download-update")
                                .primary()
                                .icon(IconName::ExternalLink)
                                .label("Download")
                                .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url))),
                        ),
                        None => el.child(
                            ui::pill("check-update")
                                .ghost()
                                .icon(IconName::RefreshCw)
                                .label("Check now")
                                .on_click(cx.listener(|this, _, _, cx| this.check_update(cx))),
                        ),
                    }),
            )
            .child(
                h_flex()
                    .gap_4()
                    .child(div().flex_1().text_color(theme.muted_foreground).child("Check for updates when Ayn starts"))
                    .child(
                        div().cursor_pointer().child(Switch::new("auto-update")
                            .checked(self.auto_update_check)
                            .accessibility_label("Check for updates when Ayn starts")
                            .on_click(cx.listener(|this, on: &bool, _, cx| this.set_auto_update_check(*on, cx)))),
                    ),
            )
    }
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(rec) = self.pending_reopen.take() {
            self.open_editor(rec, window, cx);
        }
        let mut theme = cx.theme().clone();
        if self.glass {
            // The window root paints the page background under this view, so it
            // is the one to make see-through, or the blur never shows. A theme
            // change brings the solid colour back, so this runs again then.
            if cx.theme().tokens.background.color.a > 0.6 {
                Theme::update(cx, |t| t.tokens.background = t.tokens.background.color.opacity(0.55).into());
                cx.notify();
            }
            // See-through surfaces over the blurred window.
            theme.sidebar = theme.sidebar.opacity(0.45);
            theme.colors.list = theme.colors.list.opacity(0.6);
            theme.list_hover = theme.list_hover.opacity(0.7);
        }

        // Native previews draw over everything: hide all that this screen
        // does not show. Visible ones are placed by their stage while painting.
        let mut expected = std::collections::HashSet::new();
        if !self.settings_open {
            match &self.editor {
                Some(_) => {
                    if let Some(id) = self.selected {
                        expected.insert(format!("detail-{id}"));
                    }
                }
                None if self.kind == Kind::Snippet || self.tag.is_some() => {
                    // Only cards that pass the search are on screen.
                    expected.extend(
                        self.visible(cx)
                            .iter()
                            .filter(|r| matches!(r.item, Item::Snippet(_)))
                            .map(|r| format!("card-{}", r.id)),
                    );
                }
                None => {}
            }
        }
        Previews::get(cx).host.borrow_mut().begin_frame(&expected);

        let main = match self.editor.clone() {
            _ if self.settings_open => self.render_settings(&theme, cx),
            Some(ed) => self.render_detail(ed, cx),
            None => self.render_grid(&theme, window, cx),
        };

        h_flex()
            .size_full()
            .p_3()
            .gap_3()
            .key_context("AynApp")
            .capture_key_down(|_, _, cx| Previews::get(cx).host.borrow_mut().note_input())
            .track_focus(&self.focus)
            .when(!self.glass, |el| el.bg(theme.background))
            .text_color(theme.foreground)
            .font_family(theme.font_family.clone())
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if this.recording.is_some() {
                    this.record_key(ev, cx);
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|this, _: &NewItem, window, cx| {
                if this.live() && this.tag.is_none() {
                    this.new_item(window, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                if !this.live() {
                    return;
                }
                this.close_detail(cx);
                this.settings_open = false;
                this.search.update(cx, |s, cx| s.focus(window, cx))
            }))
            .on_action(cx.listener(|this, _: &Back, _, cx| {
                if this.live() {
                    this.close_detail(cx)
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleTheme, window, cx| {
                if this.live() {
                    this.toggle_theme(window, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                if this.live() {
                    this.toggle_sidebar(cx)
                }
            }))
            .on_action(cx.listener(|this, _: &ShowNotes, w, cx| {
                if this.live() {
                    this.show_kind(Kind::Note, w, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &ShowLinks, w, cx| {
                if this.live() {
                    this.show_kind(Kind::Bookmark, w, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &ShowSnippets, w, cx| {
                if this.live() {
                    this.show_kind(Kind::Snippet, w, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &ShowPrompts, w, cx| {
                if this.live() {
                    this.show_kind(Kind::Prompt, w, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &SyncNow, _, cx| {
                if this.live() {
                    this.start_sync(cx)
                }
            }))
            .child(self.render_sidebar(&theme, window, cx))
            .child(div().flex_1().min_w_0().h_full().child(main))
    }
}
