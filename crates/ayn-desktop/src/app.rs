//! Window shell: collapsible sidebar, card grid per section, item panel.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use ayn_core::{Bookmark, Item, Kind, Note, Prompt, Record, Snippet, SnippetFile};
use gpui_kit::base::motion::transition;
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme, Icon, Theme, ThemeMode, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use uuid::Uuid;

use crate::editor::{EditorEvent, ItemEditor};
use crate::net::{self, SyncConfig, SyncReport};
use crate::store::Store;
use crate::{
    Back, FocusSearch, NewItem, ShowLinks, ShowNotes, ShowPrompts, ShowSnippets, SyncNow,
    ToggleSidebar, ToggleTheme, favicon, ui,
};
use crate::ui::IconName;

/// App version, from the workspace `Cargo.toml` (see CHANGELOG.md).
const VERSION: &str = env!("CARGO_PKG_VERSION");

const SYNC_EVERY: Duration = Duration::from_secs(60);

const KINDS: [(Kind, &str, &str, IconName); 4] = [
    (Kind::Note, "Notes", "ctrl-1", IconName::NotebookPen),
    (Kind::Bookmark, "Links", "ctrl-2", IconName::Bookmark),
    (Kind::Snippet, "Snippets", "ctrl-3", IconName::CodeXml),
    (Kind::Prompt, "Prompts", "ctrl-4", IconName::MessageSquareText),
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
    icons: HashMap<Uuid, PathBuf>,
    search: Entity<InputState>,
    selected: Option<Uuid>,
    editor: Option<Entity<ItemEditor>>,
    error: Option<SharedString>,
    /// Set when a pull changed the open record; reopened on next render,
    /// where a window is available.
    pending_reopen: Option<Record>,
    sidebar_collapsed: bool,
    /// Settings page is showing instead of a section.
    settings_open: bool,
    /// Keyboard shortcuts on (Settings). Off: they do nothing and their hints hide.
    shortcuts: bool,
    hovered: Option<Hover>,
    focus: FocusHandle,
    _editor_sub: Option<Subscription>,
    _subs: Vec<Subscription>,
    _sync_loop: Option<Task<()>>,
}

impl AppView {
    pub fn new(store: Store, window: &mut Window, cx: &mut Context<Self>) -> Self {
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
        let mut this = Self {
            store,
            sync_state: if sync.is_some() { SyncState::Done(Instant::now(), SyncReport::default()) } else { SyncState::Off },
            sync,
            kind: Kind::Note,
            records: Vec::new(),
            icons: HashMap::new(),
            search,
            selected: None,
            editor: None,
            error: None,
            pending_reopen: None,
            sidebar_collapsed,
            settings_open: false,
            shortcuts,
            hovered: None,
            focus,
            _editor_sub: None,
            _subs: subs,
            _sync_loop: None,
        };
        this.reload(cx);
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
        match self.store.list(self.kind) {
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
            }
            Err(e) => self.error = Some(format!("Could not read the local database: {e:#}").into()),
        }
        cx.notify();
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
        if kind == self.kind {
            if was_settings {
                cx.notify();
            }
            return;
        }
        self.kind = kind;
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
                if let Item::Bookmark(Bookmark { favicon: Some(f), .. }) = &rec.item
                    && let Some(p) = favicon::cached(f)
                {
                    self.icons.insert(rec.id, p);
                }
            }
            EditorEvent::Deleted(id) => {
                self.records.retain(|r| r.id != *id);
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
            .filter(|l| !l.is_empty() && !l.starts_with("```"))
            .collect::<Vec<_>>()
            .join("\n"),
        Item::Bookmark(b) => b.note.clone(),
        Item::Snippet(s) => s.files.first().map(|f| f.content.clone()).unwrap_or_default(),
        Item::Prompt(p) => p.body.clone(),
    };
    text.chars().take(320).collect()
}

const CARD_MIN_W: f32 = 200.;
const CARD_H: f32 = 196.;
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
    fn hint(&self, keys: &'static str) -> Option<Kbd> {
        self.shortcuts.then(|| ui::kbd(keys))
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
            .h(px(CARD_H))
            .p_4()
            .gap_2()
            .overflow_hidden()
            .rounded(px(12.))
            .bg(bg)
            .cursor_pointer()
            .active(|s| s.opacity(0.85))
            .child(
                h_flex().gap_2().children(icon).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(display_title(item)),
                ),
            )
            .when(!sub.is_empty() && !matches!(item, Item::Note(_)), |el| {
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
                    // One truncated row per line, so the card never shows half a
                    // line.
                    .children(
                        body.lines()
                            .take(4)
                            .map(|l| div().truncate().child(l.to_owned())),
                    ),
            )
            .when(!vars.is_empty(), |el| {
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

    /// Full-width sidebar action (theme, sync), shaped and animated like the
    /// section rows so the footer reads as part of the same list.
    #[allow(clippy::too_many_arguments)]
    fn sidebar_row(
        &self,
        id: &'static str,
        icon: IconName,
        text: &'static str,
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
            .when(labels, |el| el.child(div().flex_1().whitespace_nowrap().child(text)).children(keys))
            .on_hover(cx.listener(move |this, on: &bool, _, cx| this.set_hover(Hover::Action(id), *on, cx)))
    }

    fn render_sidebar(&self, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let target = if self.sidebar_collapsed { SIDEBAR_MIN } else { SIDEBAR_W };
        let width = transition("sidebar-w", target, ui::medium(), window, cx);
        let labels = width >= SIDEBAR_LABELS_AT;
        let dark = cx.theme().mode.is_dark();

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
            let active = kind == self.kind && !self.settings_open;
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
            .when(labels, |el| {
                el.child(div().flex_1().pl_3().font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().child("ayn"))
            })
            .child(
                ui::icon_pill("collapse")
                    .ghost()
                    .icon(collapse_icon)
                    .tooltip(if self.sidebar_collapsed { "Expand sidebar" } else { "Collapse sidebar" })
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx))),
            );

        let theme_button = self.sidebar_row(
            "theme",
            if dark { IconName::Sun } else { IconName::Moon },
            if dark { "Light mode" } else { "Dark mode" },
            self.hint("ctrl-shift-l"),
            labels,
            false,
            false,
            theme,
            window,
            cx,
        )
        .on_click(cx.listener(|this, _, window, cx| this.toggle_theme(window, cx)));

        let sync_button = self.sync.is_some().then(|| {
            let failed = matches!(self.sync_state, SyncState::Failed(_));
            self.sidebar_row(
                "sync",
                IconName::RefreshCw,
                if failed { "Retry sync" } else { "Sync now" },
                self.hint("ctrl-shift-s"),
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
            .child(div().flex_1())
            .child(
                v_flex()
                    .gap_2()
                    .when(labels, |el| {
                        el.child(
                            div()
                                .px_3()
                                .pb_1()
                                .text_size(ui::text_sm())
                                .text_color(self.error.as_ref().map(|_| theme.danger).unwrap_or(sync_color))
                                .child(self.error.clone().unwrap_or(sync_text)),
                        )
                    })
                    .children(sync_button)
                    .child(settings_button)
                    .child(theme_button),
            )
    }

    fn render_grid(&self, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let visible: Vec<Record> = self.visible(cx).into_iter().cloned().collect();
        let query = self.search.read(cx).value();

        // Columns follow the window: as many cards of at least CARD_MIN_W as fit.
        let side = if self.sidebar_collapsed { SIDEBAR_MIN } else { SIDEBAR_W };
        let main_w = (f32::from(window.viewport_size().width) - side - 12. * 3. - 24. * 2.).min(CONTENT_MAX_W);
        let cols = ((main_w + 16.) / (CARD_MIN_W + 16.)).floor().clamp(1., 8.) as u16;

        // `Styled::h` sets the frame height; `Input::h` would only size
        // multi-line inputs.
        let search_input = Input::new(&self.search)
            .prefix(div().pr_2().child(Icon::new(IconName::Search)))
            .when_some(self.hint("ctrl-k"), |el, k| el.suffix(k))
            .cleanable(true)
            .focus_bordered(false)
            .rounded(px(999.))
            .bg(theme.colors.list)
            .aria_label("Search");
        let search = h_flex()
            .gap_3()
            .child(div().flex_1().child(Styled::h(search_input.px_4(), px(ui::SEARCH_H))))
            .child(
                ui::pill("new")
                    .primary()
                    .h(px(ui::SEARCH_H))
                    .px_5()
                    .icon(IconName::Plus)
                    .label("New")
                    .children(self.hint("ctrl-n"))
                    .on_click(cx.listener(|this, _, window, cx| this.new_item(window, cx))),
            );

        let content: AnyElement = if visible.is_empty() {
            let msg: SharedString = if self.records.is_empty() {
                empty_message(self.kind).into()
            } else {
                format!("Nothing in {} matches “{}”.", label(self.kind), query.trim()).into()
            };
            div().pt_6().text_size(ui::text_base()).text_color(theme.muted_foreground).child(msg).into_any_element()
        } else {
            let mut cards = Vec::with_capacity(visible.len());
            for rec in &visible {
                cards.push(self.render_card(rec, theme, window, cx).into_any_element());
            }
            // pt leaves room for the hover lift so the top row never clips.
            div().grid().grid_cols(cols).gap_4().pt_1().pb_6().children(cards).into_any_element()
        };

        // On wide windows the content stops growing and stays centred.
        let page = v_flex()
            .relative()
            .size_full()
            .max_w(px(CONTENT_MAX_W + 48.))
            .mx_auto()
            .px_6()
            .gap_5()
            .child(div().text_size(ui::text_xl()).font_weight(FontWeight::SEMIBOLD).child(label(self.kind)))
            .child(search)
            .child(div().id("grid").flex_1().min_h_0().overflow_y_scroll().child(content));
        // Replays when the section changes.
        ui::enter(page, ("grid", self.kind as usize), cx)
    }

    fn render_detail(&self, editor: Entity<ItemEditor>, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let panel = v_flex()
            .relative()
            .size_full()
            .max_w(px(CONTENT_MAX_W + 48.))
            .mx_auto()
            .child(
                h_flex().pt_1().child(
                    ui::pill("back")
                        .ghost()
                        .icon(IconName::ArrowLeft)
                        .label(label(self.kind))
                        .children(self.hint("escape"))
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
    fn render_settings(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let row = h_flex()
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
                        "Ctrl+1 to Ctrl+4 switch sections, Ctrl+N creates, Ctrl+K searches, Esc goes back, \
                         Ctrl+B folds the sidebar, Ctrl+Shift+L switches theme. Turn them off if they \
                         clash with other apps; typing in fields is not affected.",
                    )),
            )
            .child(
                div().flex_none().child(Switch::new("shortcuts")
                    .checked(self.shortcuts)
                    .accessibility_label("Keyboard shortcuts")
                    .on_click(cx.listener(|this, on: &bool, _, cx| this.set_shortcuts(*on, cx)))),
            );
        let page = v_flex()
            .relative()
            .size_full()
            .max_w(px(CONTENT_MAX_W + 48.))
            .mx_auto()
            .px_6()
            .gap_5()
            .child(div().text_size(ui::text_xl()).font_weight(FontWeight::SEMIBOLD).child("Settings"))
            .child(
                v_flex()
                    .max_w(px(720.))
                    .gap_3()
                    .child(row)
                    .child(
                        h_flex()
                            .p_5()
                            .rounded(px(16.))
                            .bg(theme.colors.list)
                            .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child("Version"))
                            .child(div().text_color(theme.muted_foreground).child(format!("ayn {VERSION}"))),
                    ),
            );
        ui::enter(page, "settings", cx)
    }
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(rec) = self.pending_reopen.take() {
            self.open_editor(rec, window, cx);
        }
        let theme = cx.theme().clone();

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
            .track_focus(&self.focus)
            .bg(theme.background)
            .text_color(theme.foreground)
            .font_family(theme.font_family.clone())
            .on_action(cx.listener(|this, _: &NewItem, window, cx| {
                if this.shortcuts {
                    this.new_item(window, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                if !this.shortcuts {
                    return;
                }
                this.close_detail(cx);
                this.settings_open = false;
                this.search.update(cx, |s, cx| s.focus(window, cx))
            }))
            .on_action(cx.listener(|this, _: &Back, _, cx| {
                if this.shortcuts {
                    this.close_detail(cx)
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleTheme, window, cx| {
                if this.shortcuts {
                    this.toggle_theme(window, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                if this.shortcuts {
                    this.toggle_sidebar(cx)
                }
            }))
            .on_action(cx.listener(|this, _: &ShowNotes, w, cx| {
                if this.shortcuts {
                    this.show_kind(Kind::Note, w, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &ShowLinks, w, cx| {
                if this.shortcuts {
                    this.show_kind(Kind::Bookmark, w, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &ShowSnippets, w, cx| {
                if this.shortcuts {
                    this.show_kind(Kind::Snippet, w, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &ShowPrompts, w, cx| {
                if this.shortcuts {
                    this.show_kind(Kind::Prompt, w, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &SyncNow, _, cx| {
                if this.shortcuts {
                    this.start_sync(cx)
                }
            }))
            .child(self.render_sidebar(&theme, window, cx))
            .child(div().flex_1().min_w_0().h_full().child(main))
    }
}
