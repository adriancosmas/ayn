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
use crate::keys;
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
    /// Current keys per shortcut id (default or the user's choice).
    keys: HashMap<&'static str, String>,
    /// Shortcut waiting for its new keys (Settings).
    recording: Option<&'static str>,
    key_error: Option<SharedString>,
    hovered: Option<Hover>,
    /// Prompt whose Copy button shows "Copied".
    copied: Option<Uuid>,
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
        let store_keys = store.clone();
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
            keys: keys::load(&store_keys),
            recording: None,
            key_error: None,
            hovered: None,
            copied: None,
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
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copied = Some(id);
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(1500)).await;
            this.update(cx, |this, cx| {
                if this.copied == Some(id) {
                    this.copied = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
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
                        el.children(body.lines().take(4).map(|l| div().truncate().child(l.to_owned())))
                    }),
            )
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
        let copied = self.copied == Some(id);
        let title = display_title(&Item::Prompt(p.clone()));
        v_flex()
            .gap_2()
            .child(card)
            .child(
                h_flex()
                    .gap_2()
                    .px_1()
                    .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(
                        ui::pill(SharedString::from(format!("copy-{id}")))
                            .ghost()
                            .icon(if copied { IconName::Check } else { IconName::Copy })
                            .label(if copied { "Copied" } else { "Copy" })
                            .on_click(cx.listener(move |this, _, _, cx| this.copy_prompt(id, cx))),
                    ),
            )
            .when(!p.tags.is_empty(), |el| {
                el.child(
                    h_flex()
                        .gap_1p5()
                        .px_1()
                        .overflow_hidden()
                        .children(p.tags.iter().take(3).map(|t| ui::tag_chip(t.clone().into(), theme))),
                )
            })
            .into_any_element()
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
            self.hint("theme"),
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
            .when_some(self.hint("search"), |el, k| el.suffix(k))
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
                    .children(self.hint("new"))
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
                let card = self.render_card(rec, theme, window, cx).into_any_element();
                cards.push(match &rec.item {
                    Item::Prompt(p) => self.prompt_tile(rec.id, p, card, theme, cx),
                    _ => card,
                });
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
            .px_6()
            .child(
                h_flex().pt_1().child(
                    ui::pill("back")
                        .ghost()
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
                div().flex_none().child(Switch::new("shortcuts")
                    .checked(self.shortcuts)
                    .accessibility_label("Keyboard shortcuts")
                    .on_click(cx.listener(|this, on: &bool, _, cx| this.set_shortcuts(*on, cx)))),
            );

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
                        .child(toggle)
                        .child(list)
                        .when_some(self.key_error.clone(), |el, e| {
                            el.child(div().px_2().text_color(theme.danger).child(e))
                        })
                        .child(
                            h_flex()
                                .p_5()
                                .rounded(px(16.))
                                .bg(theme.colors.list)
                                .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child("Version"))
                                .child(div().text_color(theme.muted_foreground).child(format!("ayn {VERSION}"))),
                        ),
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
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if this.recording.is_some() {
                    this.record_key(ev, cx);
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|this, _: &NewItem, window, cx| {
                if this.live() {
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
