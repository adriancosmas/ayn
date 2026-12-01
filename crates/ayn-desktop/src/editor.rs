//! Item view: one editor per record, with fields that depend on the kind.
//! Edits save automatically 400ms after the last keystroke.

use std::collections::HashMap;
use std::path::PathBuf;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use ayn_core::prompt;
use ayn_core::{Bookmark, Item, Note, Prompt, Record, Snippet, SnippetFile};
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::input::{
    Editor, EditorState, Input, InputEvent, InputState, Textarea, TextareaState,
};
use gpui_kit::component::combobox::{Combobox, ComboboxEvent, ComboboxState};
use gpui_kit::component::{ActiveTheme, Disableable, Icon, Selectable, Theme, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use uuid::Uuid;

use crate::preview::{self, Previews};
use crate::store::Store;
use crate::blocks::{NoteBlocks, NoteBlocksEvent};
use crate::ui::IconName;
use crate::{favicon, net, ui};

const SAVE_DELAY: Duration = Duration::from_millis(400);
const COPIED_FOR: Duration = Duration::from_millis(1500);

pub enum EditorEvent {
    Saved(Record),
    Deleted(Uuid),
}

impl EventEmitter<EditorEvent> for ItemEditor {}

struct FileFields {
    path: Entity<InputState>,
    language: Entity<InputState>,
    content: Entity<EditorState>,
}

enum Fetch {
    Idle,
    Loading,
    Failed(SharedString),
}

enum Fields {
    Note {
        blocks: Entity<NoteBlocks>,
        scroll: ScrollHandle,
    },
    Bookmark {
        url: Entity<InputState>,
        note: Entity<TextareaState>,
        favicon: Option<String>,
        description: Option<String>,
        icon_path: Option<PathBuf>,
        fetch: Fetch,
        fetched_url: String,
    },
    Snippet {
        description: Entity<InputState>,
        files: Vec<FileFields>,
        active: usize,
        /// shadcn registry item for the install command, e.g. `@beui/number-ticker`.
        slug: Entity<InputState>,
        /// Install section: CLI (false) or Manual (true).
        manual: bool,
        /// Package manager tab: index into PACKAGE_MANAGERS.
        pm: usize,
        /// The preview fills the panel (toggled from inside the preview).
        expanded: bool,
        /// Long code shown in full ("Show code").
        code_open: bool,
        scroll: ScrollHandle,
    },
    Prompt {
        description: Entity<InputState>,
        /// Same block editor as notes; the Markdown it writes is the prompt.
        body: Entity<NoteBlocks>,
        scroll: ScrollHandle,
        vars: Vec<(SharedString, Entity<InputState>)>,
        error: Option<SharedString>,
    },
}

pub struct ItemEditor {
    store: Store,
    id: Uuid,
    title: Entity<InputState>,
    tags: Entity<TagBox>,
    /// Every tag in use, shared with the combobox footer that creates new ones.
    known_tags: Rc<RefCell<Vec<SharedString>>>,
    fields: Fields,
    last_saved: Item,
    /// Clock time of the last write, shown as the edit date.
    edited_ms: u64,
    save_error: Option<SharedString>,
    copied: Option<usize>,
    /// Delete confirmation dialog is showing.
    confirm_delete: bool,
    /// The tag menu is open; a live preview must not cover it.
    tags_open: Rc<Cell<bool>>,
    /// Fetched page title waiting for a window to apply it.
    pending_title: Option<String>,
    save_task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

type TagBox = ComboboxState<Vec<SharedString>>;

/// Snippet detail: preview stage height (collapsed).
const DETAIL_STAGE_H: f32 = 560.;
const PACKAGE_MANAGERS: [&str; 4] = ["bun", "npm", "pnpm", "yarn"];
/// `copied` slots past the file indices, so each Copy button confirms alone.
const INSTALL_COPY_SLOT: usize = 1000;
const MANUAL_COPY_SLOT: usize = 2000;

/// shadcn CLI install command for a registry item.
fn install_command(pm: &str, item: &str) -> String {
    let runner = match pm {
        "bun" => "bunx --bun",
        "pnpm" => "pnpm dlx",
        "yarn" => "yarn dlx",
        _ => "npx",
    };
    format!("{runner} shadcn@latest add {item}")
}

fn text_input(placeholder: &str, value: &str, window: &mut Window, cx: &mut App) -> Entity<InputState> {
    let (placeholder, value) = (placeholder.to_owned(), value.to_owned());
    cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(value))
}

fn code_editor(language: &str, value: &str, window: &mut Window, cx: &mut App) -> Entity<EditorState> {
    let (language, value) = (language.to_owned(), value.to_owned());
    cx.new(|cx| {
        EditorState::new(window, cx)
            .language(language)
            .line_number(true)
            .soft_wrap(true)
            .default_value(value)
    })
}

fn value<S: ReadValue + 'static>(state: &Entity<S>, cx: &App) -> String {
    state.read(cx).read_value()
}

/// Shared accessor over the three input state types.
trait ReadValue {
    fn read_value(&self) -> String;
}
impl ReadValue for InputState {
    fn read_value(&self) -> String {
        self.value().to_string()
    }
}
impl ReadValue for TextareaState {
    fn read_value(&self) -> String {
        self.value().to_string()
    }
}
impl ReadValue for EditorState {
    fn read_value(&self) -> String {
        self.value().to_string()
    }
}

impl ItemEditor {
    pub fn new(
        store: Store,
        record: Record,
        all_tags: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let item = record.item.clone();
        let title_text = match &item {
            Item::Bookmark(b) => b.title.clone().unwrap_or_default(),
            other => other.title().to_owned(),
        };
        let title_hint = match &item {
            Item::Bookmark(_) => "Title (filled from the page)",
            _ => "Untitled",
        };
        let title = text_input(title_hint, &title_text, window, cx);
        let mut subs = vec![cx.subscribe_in(&title, window, Self::on_change)];

        // Tags: pick from every tag in use, or create one from the search text.
        let mine: Vec<SharedString> = tags(&item).into_iter().map(SharedString::from).collect();
        let mut known: Vec<SharedString> = all_tags.into_iter().map(SharedString::from).collect();
        known.extend(mine.iter().cloned());
        known.sort_by_key(|t| t.to_lowercase());
        known.dedup();
        let known_tags = Rc::new(RefCell::new(known.clone()));
        let tag_box = cx.new(|cx| {
            let mut state = ComboboxState::new(known, Vec::new(), window, cx).multiple(true).searchable(true);
            state.set_selected_values(&mine, window, cx);
            state
        });
        subs.push(cx.subscribe_in(&tag_box, window, |this, _, _: &ComboboxEvent<Vec<SharedString>>, _, cx| {
            this.schedule_save(cx)
        }));

        let fields = match &item {
            Item::Note(n) => {
                let body = n.body.clone();
                let scroll = ScrollHandle::new();
                let handle = scroll.clone();
                let blocks = cx.new(|cx| NoteBlocks::new(&body, handle, window, cx));
                subs.push(cx.subscribe_in(&blocks, window, |this, _, _: &NoteBlocksEvent, _, cx| {
                    this.schedule_save(cx)
                }));
                Fields::Note { blocks, scroll }
            }
            Item::Bookmark(b) => {
                let url = text_input("https://", &b.url, window, cx);
                let note = cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .placeholder("Why you saved it")
                        .default_value(b.note.clone())
                });
                subs.push(cx.subscribe_in(&url, window, Self::on_url_event));
                subs.push(cx.subscribe_in(&note, window, Self::on_change));
                let icon_path = b.favicon.as_deref().and_then(favicon::cached);
                Fields::Bookmark {
                    url,
                    note,
                    favicon: b.favicon.clone(),
                    description: b.description.clone(),
                    icon_path,
                    fetch: Fetch::Idle,
                    // Fetched before means title and description are known.
                    fetched_url: if b.title.is_some() && b.description.is_some() { b.url.clone() } else { String::new() },
                }
            }
            Item::Snippet(s) => {
                let description = text_input("What it does", &s.description, window, cx);
                subs.push(cx.subscribe_in(&description, window, Self::on_change));
                let mut files = Vec::new();
                let source = if s.files.is_empty() { vec![SnippetFile::default()] } else { s.files.clone() };
                for f in &source {
                    let ff = Self::file_fields(f, window, cx);
                    subs.extend(Self::subscribe_file(&ff, window, cx));
                    files.push(ff);
                }
                let slug = text_input("@beui/number-ticker or a registry URL", s.slug.as_deref().unwrap_or(""), window, cx);
                subs.push(cx.subscribe_in(&slug, window, Self::on_change));
                Fields::Snippet {
                    description,
                    files,
                    active: 0,
                    slug,
                    manual: false,
                    pm: 0,
                    expanded: false,
                    code_open: false,
                    scroll: ScrollHandle::new(),
                }
            }
            Item::Prompt(p) => {
                let description = text_input("When to use it", &p.description, window, cx);
                let text = p.body.clone();
                let scroll = ScrollHandle::new();
                let handle = scroll.clone();
                let body = cx.new(|cx| NoteBlocks::new(&text, handle, window, cx));
                subs.push(cx.subscribe_in(&description, window, Self::on_change));
                subs.push(cx.subscribe_in(&body, window, |this, _, _: &NoteBlocksEvent, window, cx| {
                    this.sync_prompt_vars(window, cx);
                    this.schedule_save(cx);
                }));
                Fields::Prompt { description, body, scroll, vars: Vec::new(), error: None }
            }
        };

        let mut this = Self {
            store,
            id: record.id,
            title,
            tags: tag_box,
            known_tags,
            fields,
            last_saved: item,
            edited_ms: record.hlc.ms,
            save_error: None,
            copied: None,
            confirm_delete: false,
            tags_open: Rc::new(Cell::new(false)),
            pending_title: None,
            save_task: None,
            _subs: subs,
        };
        this.sync_prompt_vars(window, cx);
        if let Fields::Bookmark { icon_path: None, favicon: Some(url), .. } = &this.fields {
            this.load_icon(url.clone(), cx);
        }
        // A link saved without metadata (offline, or synced from the web app
        // before its fetch finished) gets it the first time it is opened.
        // Links saved before descriptions existed fetch once to get one.
        if matches!(&this.last_saved, Item::Bookmark(b) if (b.title.is_none() || b.description.is_none()) && !b.url.is_empty()) {
            this.fetch_meta(false, cx);
        }
        this
    }

    /// The preview asked to fill the panel (or shrink back).
    pub fn toggle_preview_expanded(&mut self, cx: &mut Context<Self>) {
        if let Fields::Snippet { expanded, .. } = &mut self.fields {
            *expanded = !*expanded;
            cx.notify();
        }
    }

    /// True when the editor is showing exactly `item` with no pending edits.
    pub fn shows(&self, item: &Item) -> bool {
        self.save_task.is_none() && self.last_saved == *item
    }

    pub fn focus_first(&self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.fields {
            Fields::Bookmark { url, .. } if value(url, cx).is_empty() => {
                url.update(cx, |s, cx| s.focus(window, cx))
            }
            _ => self.title.update(cx, |s, cx| s.focus(window, cx)),
        }
    }

    fn file_fields(f: &SnippetFile, window: &mut Window, cx: &mut Context<Self>) -> FileFields {
        FileFields {
            path: text_input("components/ui/button.tsx", &f.path, window, cx),
            language: text_input("tsx", &f.language, window, cx),
            content: code_editor(&f.language, &f.content, window, cx),
        }
    }

    fn subscribe_file(ff: &FileFields, window: &mut Window, cx: &mut Context<Self>) -> Vec<Subscription> {
        let content = ff.content.clone();
        vec![
            cx.subscribe_in(&ff.path, window, Self::on_change),
            cx.subscribe_in(&ff.content, window, Self::on_change),
            cx.subscribe_in(&ff.language, window, move |this, lang, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::Change) {
                    let lang = value(lang, cx);
                    content.update(cx, |s, cx| s.set_highlighter(lang, cx));
                }
                this.on_change(lang, ev, window, cx);
            }),
        ]
    }

    fn on_change<S>(&mut self, _: &Entity<S>, ev: &InputEvent, _: &mut Window, cx: &mut Context<Self>) {
        if matches!(ev, InputEvent::Change) {
            self.schedule_save(cx);
        }
    }

    fn on_url_event(
        &mut self,
        state: &Entity<InputState>,
        ev: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
            self.fetch_meta(false, cx);
        }
        self.on_change(state, ev, window, cx);
    }

    /// Rebuild the fill-in form when the set of `{{variables}}` changes,
    /// keeping values already typed for names that remain.
    fn sync_prompt_vars(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Fields::Prompt { body, vars, error, .. } = &mut self.fields else { return };
        let src = body.read(cx).markdown(cx);
        let wanted: Vec<(String, Option<String>)> = prompt::variables(&src)
            .into_iter()
            .map(|v| (v.name.to_owned(), v.default.map(str::to_owned)))
            .collect();
        let same = wanted.len() == vars.len()
            && wanted.iter().zip(vars.iter()).all(|((n, _), (m, _))| n == m.as_ref());
        if same {
            return;
        }
        let mut old: HashMap<SharedString, Entity<InputState>> = vars.drain(..).collect();
        for (name, default) in wanted {
            let key: SharedString = name.clone().into();
            let state = old.remove(&key).unwrap_or_else(|| {
                let hint = default.unwrap_or_else(|| format!("Value for {name}"));
                cx.new(|cx| InputState::new(window, cx).placeholder(hint))
            });
            vars.push((key, state));
        }
        *error = None;
        cx.notify();
    }

    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        self.save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            this.update(cx, |this, cx| this.save_now(cx)).ok();
        }));
    }

    /// Write pending edits immediately. The app calls this before switching
    /// items so a change typed in the last 400ms is not lost.
    pub fn save_now(&mut self, cx: &mut Context<Self>) {
        self.save_task = None;
        let item = self.current_item(cx);
        if item == self.last_saved {
            return;
        }
        match self.store.save(Some(self.id), item) {
            Ok(rec) => {
                self.last_saved = rec.item.clone();
                self.edited_ms = rec.hlc.ms;
                self.save_error = None;
                cx.emit(EditorEvent::Saved(rec));
            }
            Err(e) => self.save_error = Some(format!("Not saved: {e:#}").into()),
        }
        cx.notify();
    }

    fn current_tags(&self, cx: &App) -> Vec<String> {
        self.tags.read(cx).selected_values().into_iter().map(String::from).collect()
    }

    fn current_item(&self, cx: &App) -> Item {
        let title = value(&self.title, cx);
        let tag_list = self.current_tags(cx);
        match &self.fields {
            Fields::Note { blocks, .. } => Item::Note(Note {
                title,
                body: blocks.read(cx).markdown(cx),
                tags: tag_list,
            }),
            Fields::Bookmark { url, note, favicon, description, .. } => Item::Bookmark(Bookmark {
                url: value(url, cx).trim().to_owned(),
                title: (!title.is_empty()).then_some(title),
                favicon: favicon.clone(),
                description: description.clone(),
                note: value(note, cx),
                tags: tag_list.clone(),
            }),
            Fields::Snippet { description, files, slug, .. } => {
                let slug = Some(value(slug, cx).trim().to_owned()).filter(|s| !s.is_empty());
                Item::Snippet(Snippet {
                    title,
                    description: value(description, cx),
                    files: files
                        .iter()
                        .map(|f| SnippetFile {
                            path: value(&f.path, cx),
                            language: value(&f.language, cx),
                            content: value(&f.content, cx),
                        })
                        .collect(),
                    tags: tag_list.clone(),
                    slug,
                })
            }
            Fields::Prompt { description, body, .. } => Item::Prompt(Prompt {
                title,
                description: value(description, cx),
                body: body.read(cx).markdown(cx),
                tags: tag_list.clone(),
            }),
        }
    }

    fn delete(&mut self, cx: &mut Context<Self>) {
        self.confirm_delete = false;
        self.save_task = None;
        match self.store.delete(self.id) {
            Ok(()) => cx.emit(EditorEvent::Deleted(self.id)),
            Err(e) => {
                self.save_error = Some(format!("Not deleted: {e:#}").into());
                cx.notify();
            }
        }
    }

    // ---- bookmarks -------------------------------------------------------

    fn fetch_meta(&mut self, force: bool, cx: &mut Context<Self>) {
        let Fields::Bookmark { url, fetch, fetched_url, .. } = &mut self.fields else { return };
        let target = value(url, cx).trim().to_owned();
        if target.is_empty() || (!force && *fetched_url == target) {
            return;
        }
        *fetched_url = target.clone();
        *fetch = Fetch::Loading;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { net::fetch_link_meta(&target) })
                .await;
            this.update(cx, |this, cx| this.apply_meta(result, cx)).ok();
        })
        .detach();
    }

    fn apply_meta(&mut self, result: anyhow::Result<ayn_core::linkmeta::LinkMeta>, cx: &mut Context<Self>) {
        let title_state = self.title.clone();
        let Fields::Bookmark { fetch, favicon, icon_path, description, .. } = &mut self.fields else { return };
        match result {
            Ok(meta) => {
                *fetch = Fetch::Idle;
                // Fill the title only if the user has not typed one.
                if let Some(t) = meta.title.filter(|_| value(&title_state, cx).is_empty()) {
                    self.pending_title = Some(t);
                }
                *icon_path = None;
                // An empty string marks "fetched, page has no description" so
                // the link is not fetched again on every open.
                *description = Some(meta.description.clone().unwrap_or_default());
                *favicon = meta.favicon.clone();
                if let Some(url) = meta.favicon {
                    self.load_icon(url, cx);
                }
                self.schedule_save(cx);
            }
            Err(e) => *fetch = Fetch::Failed(format!("Could not read the page: {e:#}").into()),
        }
        cx.notify();
    }

    fn load_icon(&mut self, url: String, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let path = cx.background_executor().spawn(async move { favicon::download(&url) }).await;
            if let Ok(path) = path {
                this.update(cx, |this, cx| {
                    if let Fields::Bookmark { icon_path, .. } = &mut this.fields {
                        *icon_path = Some(path);
                        cx.notify();
                    }
                })
                .ok();
            }
        })
        .detach();
    }

    // ---- copy ------------------------------------------------------------

    fn copy(&mut self, slot: usize, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copied = Some(slot);
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            this.update(cx, |this, cx| {
                if this.copied == Some(slot) {
                    this.copied = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn copy_prompt(&mut self, cx: &mut Context<Self>) {
        let Fields::Prompt { body, vars, error, .. } = &mut self.fields else { return };
        let values: HashMap<String, String> =
            vars.iter().map(|(n, s)| (n.to_string(), value(s, cx))).collect();
        match prompt::render(&body.read(cx).markdown(cx), &values) {
            Ok(text) => {
                *error = None;
                self.copy(0, text, cx);
            }
            Err(missing) => {
                *error = Some(format!("Fill in {} before copying.", missing.0.join(", ")).into());
                cx.notify();
            }
        }
    }

    fn add_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ff = Self::file_fields(&SnippetFile::default(), window, cx);
        let subs = Self::subscribe_file(&ff, window, cx);
        self._subs.extend(subs);
        if let Fields::Snippet { files, active, .. } = &mut self.fields {
            files.push(ff);
            *active = files.len() - 1;
        }
        self.schedule_save(cx);
        cx.notify();
    }

    fn remove_file(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Fields::Snippet { files, active, .. } = &mut self.fields
            && files.len() > 1
        {
            files.remove(ix);
            *active = (*active).min(files.len() - 1);
            self.schedule_save(cx);
            cx.notify();
        }
    }
}

fn tags(item: &Item) -> Vec<String> {
    match item {
        Item::Note(n) => n.tags.clone(),
        Item::Bookmark(b) => b.tags.clone(),
        Item::Snippet(s) => s.tags.clone(),
        Item::Prompt(p) => p.tags.clone(),
    }
}

impl Render for ItemEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(t) = self.pending_title.take() {
            // `set_value` emits no change event, so save explicitly.
            self.title.update(cx, |s, cx| s.set_value(t, window, cx));
            self.schedule_save(cx);
        }
        let theme = cx.theme().clone();
        let delete = ui::icon_pill("delete")
            .ghost()
            .icon(IconName::Trash)
            .tooltip("Delete")
            .on_click(cx.listener(|this, _, _, cx| {
                this.confirm_delete = true;
                cx.notify();
            }));
        let title_input = div().flex_1().font_weight(FontWeight::BOLD).child(
            // 60px frame and a 1.25 line: the input's own 20px line would
            // draw a caret far shorter than the xl title.
            Styled::h(
                Input::new(&self.title)
                    .appearance(false)
                    .text_size(ui::text_xl())
                    .line_height(relative(1.25))
                    .aria_label("Title"),
                px(60.),
            ),
        );

        let body: AnyElement = match &self.fields {
            Fields::Note { blocks, scroll } => self.render_note(blocks.clone(), scroll),
            Fields::Bookmark { .. } => self.render_bookmark(&theme, cx),
            Fields::Snippet { .. } => self.render_snippet(cx),
            Fields::Prompt { .. } => self.render_prompt(&theme, window, cx),
        };

        let tags = self.render_tags(cx);
        let content = {
            let narrow_tags = !matches!(self.fields, Fields::Note { .. });
            v_flex()
                .size_full()
                .child(h_flex().gap_2().px_6().pt_5().child(title_input).child(delete))
                // Inputs inset their text (10px plus the big title's side bearing);
                // the date and tags are nudged to start where the title and body text do.
                .child(div().px_6().pl(px(38.)).pt_1().text_color(theme.muted_foreground).child(format!("Edited {}", ui::date_full(self.edited_ms))))
                .child(div().px_6().pl(px(35.)).pt_2().pb_4().when(narrow_tags, |el| el.max_w(px(560.))).child(tags))
                .child(div().flex_1().min_h_0().child(body))
        };

        v_flex()
            .relative()
            .size_full()
            .child(content)
            .when_some(self.save_error.clone(), |el, err| {
                el.child(div().px_6().py_2().text_size(ui::text_base()).text_color(theme.danger).child(err))
            })
            .when(self.confirm_delete, |el| el.child(self.render_confirm_delete(&theme, cx)))
    }
}

impl ItemEditor {
    fn kind_name(&self) -> &'static str {
        match self.last_saved {
            Item::Note(_) => "note",
            Item::Bookmark(_) => "link",
            Item::Snippet(_) => "snippet",
            Item::Prompt(_) => "prompt",
        }
    }

    /// Modal over the item card: deleting needs a second, explicit click.
    fn render_confirm_delete(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let kind = self.kind_name();
        div()
            .id("confirm-delete")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .bg(theme.background.opacity(0.7))
            .on_click(cx.listener(|this, _, _, cx| {
                this.confirm_delete = false;
                cx.notify();
            }))
            .child(
                v_flex()
                    .id("confirm-delete-card")
                    .w(px(360.))
                    .p_5()
                    .gap_4()
                    .rounded(px(16.))
                    .bg(theme.popover)
                    .shadow_lg()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(ui::text_lg())
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(format!("Delete this {kind}?")),
                            )
                            .child(
                                div()
                                    .text_size(ui::text_base())
                                    .text_color(theme.muted_foreground)
                                    .child("It is removed from this device and from synced devices. This cannot be undone."),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .justify_end()
                            .child(ui::pill("cancel-delete").ghost().label("Cancel").on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.confirm_delete = false;
                                    cx.notify();
                                },
                            )))
                            .child(
                                ui::pill("confirm-delete-button")
                                    .danger()
                                    .icon(IconName::Trash)
                                    .label("Delete")
                                    .on_click(cx.listener(|this, _, _, cx| this.delete(cx))),
                            ),
                    ),
            )
    }

    fn render_note(&self, blocks: Entity<NoteBlocks>, scroll: &ScrollHandle) -> AnyElement {
        div()
            .id("note-scroll")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(scroll)
            .px_6()
            .pb_6()
            // The 20px grip column hangs into the padding, so the text lines up with the title.
            .child(div().ml(px(-20.)).child(blocks))
            .into_any_element()
    }

    fn render_tags(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tags_open = self.tags_open.clone();
        let state = self.tags.clone();
        let known = self.known_tags.clone();
        let editor = cx.entity().downgrade();
        Combobox::new(&self.tags)
            .appearance(false)
            .placeholder("Add tags")
            .search_placeholder("Find or create a tag")
            // Selected tags as dot chips, then the add button; any click opens
            // the list to pick, remove or create tags.
            .render_trigger(move |trigger, _, cx| {
                tags_open.set(trigger.is_open());
                let theme = cx.theme().clone();
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .children(trigger.selection().iter().map(|(_, tag)| ui::tag_chip(tag.clone(), &theme)))
                    .child(
                        h_flex()
                            .h(px(26.))
                            .px_2p5()
                            // Pull the hover pill left so its icon lines up with
                            // the title text; the padding only shows on hover.
                            .when(trigger.selection().is_empty(), |el| el.ml(px(-10.)))
                            .gap_1p5()
                            .rounded(px(999.))
                            .cursor_pointer()
                            .text_size(rems(0.833))
                            .text_color(theme.muted_foreground)
                            .hover(|s| s.bg(theme.muted))
                            .child(Icon::new(IconName::Plus).size(px(12.)))
                            .child("Add tags"),
                    )
            })
            // The footer renders while the combobox state is mid-update, so it
            // cannot read the search text; the click handler reads it instead.
            .footer(move |_, cx| {
                let (state, known, editor) = (state.clone(), known.clone(), editor.clone());
                h_flex()
                    .id("create-tag")
                    .h(px(ui::BTN_H))
                    .px_3()
                    .gap_2()
                    .rounded(px(8.))
                    .cursor_pointer()
                    .text_color(cx.theme().muted_foreground)
                    .hover(|s| s.bg(cx.theme().accent))
                    .child(Icon::new(IconName::Plus))
                    .child("Create tag from search")
                    .on_click(move |_, window, cx| {
                        let query = state.read(cx).query(cx).trim().to_owned();
                        if query.is_empty() {
                            return;
                        }
                        let tag = SharedString::from(query);
                        if !known.borrow().iter().any(|t| t.eq_ignore_ascii_case(&tag)) {
                            known.borrow_mut().push(tag.clone());
                        }
                        let items = known.borrow().clone();
                        state.update(cx, |s, cx| {
                            let mut selected = s.selected_values();
                            if !selected.iter().any(|t| t.eq_ignore_ascii_case(&tag)) {
                                selected.push(tag.clone());
                            }
                            s.set_items(items, window, cx);
                            s.set_selected_values(&selected, window, cx);
                        });
                        editor.update(cx, |e, cx| e.schedule_save(cx)).ok();
                    })
                    .into_any_element()
            })
    }

    fn render_bookmark(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let Fields::Bookmark { url, note, icon_path, fetch, .. } = &self.fields else { unreachable!() };
        let url_text = value(url, cx);

        // Favicon sits inside the URL field so the field keeps the page's left
        // edge; a fixed 16px box keeps the text from shifting when it arrives.
        let icon = div().size_4().flex_none().mr_2().map(|el| match icon_path {
            Some(p) => el.child(img(p.clone()).size_4()),
            None => el.child(div().size_4().rounded_sm().bg(theme.muted)),
        });

        let status: Option<(SharedString, Hsla)> = match fetch {
            Fetch::Loading => Some(("Reading title and icon…".into(), theme.muted_foreground)),
            Fetch::Failed(msg) => Some((msg.clone(), theme.danger)),
            Fetch::Idle => None,
        };

        v_flex()
            .px_6()
            .gap_3()
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(url).prefix(icon).aria_label("URL")))
                    .child(
                        ui::icon_pill("refetch")
                            .ghost()
                            .icon(IconName::RefreshCw)
                            .tooltip("Fetch title and icon again")
                            .on_click(cx.listener(|this, _, _, cx| this.fetch_meta(true, cx))),
                    )
                    .child(
                        ui::pill("open")
                            .primary()
                            .icon(IconName::ExternalLink)
                            .label("Open")
                            .disabled(url_text.trim().is_empty())
                            .on_click(cx.listener(move |_, _, _, cx| cx.open_url(url_text.trim()))),
                    ),
            )
            .when_some(status, |el, (msg, color)| el.child(div().text_size(ui::text_base()).text_color(color).child(msg)))
            .child(Textarea::new(note).bordered(false).h(rems(10.)))
            .into_any_element()
    }

    fn render_snippet(&self, cx: &mut Context<Self>) -> AnyElement {
        let Fields::Snippet { description, files, active, slug, manual, pm, expanded, code_open, scroll } = &self.fields else {
            unreachable!()
        };
        let (active, manual, pm, expanded, code_open) = (*active, *manual, *pm, *expanded, *code_open);
        let theme = cx.theme().clone();
        let saved = match &self.last_saved {
            Item::Snippet(s) => s.clone(),
            _ => Snippet::default(),
        };

        // ---- preview stage ----
        let stage_h = if expanded { None } else { Some(px(DETAIL_STAGE_H)) };
        let stage = self.render_stage(&saved, scroll.clone(), stage_h, &theme, cx);
        if expanded {
            return div().size_full().px_6().pb_6().child(stage).into_any_element();
        }
        // A snippet with nothing to render (a new one, plain CSS) gets no empty
        // stage: one hint line under the code says what previews.
        let previewable = preview::enabled() && preview::is_previewable(&saved);
        let preview_hint = if !preview::platform_supported() {
            "Live preview is available on Windows and macOS."
        } else if !preview::enabled() {
            "Live preview is turned off (AYN_NO_PREVIEW is set)."
        } else {
            "Live preview shows React (.tsx, .jsx) and HTML files."
        };
        let section = |title: &'static str, hint: Option<&'static str>, body: AnyElement| {
            v_flex()
                .gap_3()
                .child(
                    v_flex()
                        .gap_1()
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                        .when_some(hint, |el, h| el.child(div().text_color(theme.muted_foreground).child(h))),
                )
                .child(body)
        };

        // ---- code panel: file tabs, copy, path/language, editor ----
        let mut tabs = h_flex().p_1().gap_1().rounded(px(999.)).bg(theme.muted);
        for (ix, f) in files.iter().enumerate() {
            let path = value(&f.path, cx);
            let name = path.rsplit('/').next().filter(|n| !n.is_empty()).map(str::to_owned).unwrap_or_else(|| format!("File {}", ix + 1));
            tabs = tabs.child(
                ui::pill(("file", ix))
                    .ghost()
                    .h(px(28.))
                    .px_3()
                    .text_size(rems(0.833))
                    .label(name)
                    .selected(ix == active)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Fields::Snippet { active, .. } = &mut this.fields {
                            *active = ix;
                            cx.notify();
                        }
                    })),
            );
        }
        let file = &files[active];
        let content = value(&file.content, cx);
        let lines = content.lines().count().max(1);
        let copied = self.copied == Some(active);
        let code_panel = v_flex()
            .p_3()
            .gap_3()
            .rounded(px(20.))
            .bg(theme.muted.opacity(0.4))
            .child(
                h_flex()
                    .gap_2()
                    .child(tabs)
                    .child(
                        ui::icon_pill("add-file")
                            .ghost()
                            .icon(IconName::FilePlus)
                            .tooltip("Add file")
                            .on_click(cx.listener(|this, _, window, cx| this.add_file(window, cx))),
                    )
                    .child(div().flex_1())
                    .when(files.len() > 1, |el| {
                        el.child(
                            ui::icon_pill("remove-file")
                                .ghost()
                                .icon(IconName::X)
                                .tooltip("Remove this file")
                                .on_click(cx.listener(move |this, _, _, cx| this.remove_file(active, cx))),
                        )
                    })
                    .child(
                        ui::icon_pill("copy")
                            .ghost()
                            .icon(if copied { IconName::Check } else { IconName::Copy })
                            .tooltip(if copied { "Copied" } else { "Copy code" })
                            .on_click(cx.listener(move |this, _, _, cx| this.copy(active, content.clone(), cx))),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&file.path).aria_label("File path")))
                    .child(div().w(rems(7.)).child(Input::new(&file.language).aria_label("Language"))),
            )
            .child({
                // Full height (no inner scroll); long code folds to FOLD_LINES
                // behind a fade until "Show code".
                let panel_bg = theme.background;
                let foldable = lines > ui::FOLD_LINES;
                let shown = if foldable && !code_open { ui::FOLD_LINES } else { lines };
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .relative()
                            .p_3()
                            .rounded(px(14.))
                            .overflow_hidden()
                            .bg(panel_bg)
                            .child(Styled::h(
                                Editor::new(&file.content).bordered(false).appearance(false),
                                px(shown as f32 * 20. + 24.),
                            ))
                            .when(foldable && !code_open, |el| {
                                el.child(ui::fold_fade(
                                    panel_bg,
                                    ui::pill("show-code")
                                        .h(px(30.))
                                        .text_size(rems(0.833))
                                        .label(format!("Show code ({lines} lines)"))
                                        .on_click(cx.listener(|this, _, _, cx| this.set_code_open(true, cx))),
                                ))
                            }),
                    )
                    .when(foldable && code_open, |el| {
                        el.child(
                            h_flex().justify_center().child(
                                ui::pill("hide-code")
                                    .ghost()
                                    .h(px(30.))
                                    .text_size(rems(0.833))
                                    .label("Hide code")
                                    .on_click(cx.listener(|this, _, _, cx| this.set_code_open(false, cx))),
                            ),
                        )
                    })
            });

        // ---- install ----
        let install = self.render_install(&saved, slug, manual, pm, &theme, cx);

        div()
            .id("snippet-scroll")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(scroll)
            .child(
                v_flex()
                    .px_6()
                    .pb_8()
                    .gap_5()
                    .child(Input::new(description).aria_label("Description"))
                    .when(previewable, |el| el.child(section("Preview", None, stage)))
                    .child(section("Code", (!previewable).then_some(preview_hint), code_panel.into_any_element()))
                    .child(install),
            )
            .into_any_element()
    }

    /// The live preview, or a note saying why there is none. While the tag
    /// menu or a dialog is open, or the stage is scrolled partly out of view,
    /// the native web view is hidden: it would draw over them.
    fn render_stage(
        &self,
        saved: &Snippet,
        scroll: ScrollHandle,
        height: Option<Pixels>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = format!("detail-{}", self.id);
        let frame = || {
            div()
                .relative()
                .w_full()
                .map(|el| match height {
                    Some(h) => el.h(h),
                    None => el.size_full(),
                })
                .rounded(px(20.))
                .overflow_hidden()
                .bg(theme.background)
        };
        let note = |text: &'static str| {
            frame()
                .flex()
                .items_center()
                .justify_center()
                .text_color(theme.muted_foreground)
                .child(text)
                .into_any_element()
        };
        if !preview::enabled() {
            return note(if preview::platform_supported() {
                "Live preview is turned off (AYN_NO_PREVIEW is set)."
            } else {
                "Live preview is available on Windows and macOS."
            });
        }
        if !preview::is_previewable(saved) {
            return note("Live preview shows React (.tsx, .jsx) and HTML files.");
        }
        let previews = Previews::get(cx);
        let Some(html) = preview::page(saved, &previews.library.borrow(), cx.theme().mode.is_dark(), true, 20.) else {
            return note("Live preview shows React (.tsx, .jsx) and HTML files.");
        };
        let blocked = self.confirm_delete || self.tags_open.get();
        frame()
            .child(
                canvas(
                    move |bounds, window, _| {
                        let viewport = scroll.bounds();
                        let fully_visible = viewport.size.height <= px(0.)
                            || (bounds.top() >= viewport.top() && bounds.bottom() <= viewport.bottom());
                        let mut host = previews.host.borrow_mut();
                        if blocked || !fully_visible {
                            host.hide(&key);
                        } else {
                            host.place(&key, &html, bounds, window);
                        }
                    },
                    |_, _, _, _| {},
                )
                .size_full(),
            )
            .into_any_element()
    }

    fn render_install(
        &self,
        saved: &Snippet,
        slug: &Entity<InputState>,
        manual: bool,
        pm: usize,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let segment = |id: &'static str, label: &'static str, on: bool| {
            ui::pill(id).ghost().h(px(30.)).px_3().text_size(rems(0.833)).label(label).selected(on)
        };
        let mode = h_flex()
            .p_1()
            .gap_1()
            .rounded(px(999.))
            .bg(theme.muted)
            .child(segment("install-cli", "CLI", !manual).on_click(cx.listener(|this, _, _, cx| this.set_install(Some(false), None, cx))))
            .child(segment("install-manual", "Manual", manual).on_click(cx.listener(|this, _, _, cx| this.set_install(Some(true), None, cx))));

        let body: AnyElement = if !manual {
            let item = value(slug, cx).trim().to_owned();
            let command = install_command(PACKAGE_MANAGERS[pm], &item);
            let copied = self.copied == Some(INSTALL_COPY_SLOT);
            let mut pms = h_flex().gap_1();
            for (ix, name) in PACKAGE_MANAGERS.iter().enumerate() {
                pms = pms.child(
                    ui::pill(("pm", ix))
                        .ghost()
                        .h(px(26.))
                        .px_2p5()
                        .text_size(rems(0.833))
                        .label(*name)
                        .selected(ix == pm)
                        .on_click(cx.listener(move |this, _, _, cx| this.set_install(None, Some(ix), cx))),
                );
            }
            let cmd = command.clone();
            v_flex()
                .p_2()
                .gap_2()
                .rounded(px(16.))
                .bg(theme.muted.opacity(0.5))
                .child(
                    h_flex().gap_2().child(pms).child(div().flex_1()).child(
                        ui::icon_pill("copy-install")
                            .ghost()
                            .icon(if copied { IconName::Check } else { IconName::Copy })
                            .tooltip(if copied { "Copied" } else { "Copy command" })
                            .disabled(item.is_empty())
                            .on_click(cx.listener(move |this, _, _, cx| this.copy(INSTALL_COPY_SLOT, cmd.clone(), cx))),
                    ),
                )
                .child(
                    div()
                        .px_4()
                        .py_3()
                        .rounded(px(12.))
                        .bg(theme.background)
                        .font_family(theme.mono_font_family.clone())
                        .text_size(rems(0.833))
                        .map(|el| {
                            if item.is_empty() {
                                el.text_color(theme.muted_foreground).child("Add the registry item below to get the install command.")
                            } else {
                                el.child(format!("$ {command}"))
                            }
                        }),
                )
                .child(
                    h_flex()
                        .gap_3()
                        .px_2()
                        .child(div().flex_none().text_size(rems(0.833)).text_color(theme.muted_foreground).child("Registry item"))
                        .child(div().flex_1().child(Input::new(slug).aria_label("Registry item"))),
                )
                .into_any_element()
        } else {
            let mut list = v_flex().gap_2();
            for (ix, f) in saved.files.iter().enumerate() {
                let slot = MANUAL_COPY_SLOT + ix;
                let copied = self.copied == Some(slot);
                let content = f.content.clone();
                let path = if f.path.is_empty() { format!("File {}", ix + 1) } else { f.path.clone() };
                list = list.child(
                    h_flex()
                        .p_3()
                        .gap_3()
                        .rounded(px(12.))
                        .bg(theme.muted.opacity(0.5))
                        .child(div().text_color(theme.muted_foreground).child("Create"))
                        .child(div().flex_1().min_w_0().truncate().font_family(theme.mono_font_family.clone()).child(path))
                        .child(
                            ui::pill(("copy-manual", ix))
                                .ghost()
                                .h(px(30.))
                                .text_size(rems(0.833))
                                .icon(if copied { IconName::Check } else { IconName::Copy })
                                .label(if copied { "Copied" } else { "Copy source" })
                                .on_click(cx.listener(move |this, _, _, cx| this.copy(slot, content.clone(), cx))),
                        ),
                );
            }
            list.into_any_element()
        };

        v_flex()
            .gap_3()
            .child(
                v_flex()
                    .gap_1()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Install"))
                    .child(div().text_color(theme.muted_foreground).child("Add it with the shadcn CLI, or copy the source manually.")),
            )
            // A row so the switch keeps its own width instead of stretching.
            .child(h_flex().child(mode))
            .child(body)
    }

    fn set_code_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if let Fields::Snippet { code_open, .. } = &mut self.fields {
            *code_open = open;
            cx.notify();
        }
    }

    fn set_install(&mut self, manual: Option<bool>, pm: Option<usize>, cx: &mut Context<Self>) {
        if let Fields::Snippet { manual: m, pm: p, .. } = &mut self.fields {
            if let Some(v) = manual {
                *m = v;
            }
            if let Some(v) = pm {
                *p = v;
            }
            cx.notify();
        }
    }

    fn render_prompt(&self, theme: &Theme, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Fields::Prompt { body, scroll, vars, error, .. } = &self.fields else { unreachable!() };
        let copied = self.copied == Some(0);

        let form = if vars.is_empty() {
            div().into_any_element()
        } else {
            v_flex()
                .gap_2()
                .children(vars.iter().map(|(name, state)| {
                    h_flex()
                        .gap_3()
                        .child(
                            div()
                                .w(rems(9.))
                                .flex_none()
                                .text_size(ui::text_base())
                                .font_family(theme.mono_font_family.clone())
                                .child(name.clone()),
                        )
                        .child(div().flex_1().child(Input::new(state).aria_label(name.clone())))
                }))
                .into_any_element()
        };

        v_flex()
            .size_full()
            .px_6()
            .pb_4()
            .gap_3()
            .child(
                div()
                    .id("prompt-scroll")
                    .flex_1()
                    .min_h(rems(8.))
                    .overflow_y_scroll()
                    .track_scroll(scroll)
                    .child(div().ml(px(-20.)).child(body.clone())),
            )
            .child(form)
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    // Left of the button: the error, else a hint on fill-in fields.
                    .child(match error.clone() {
                        Some(err) => div().flex_1().text_size(ui::text_base()).text_color(theme.danger).child(err),
                        None if vars.is_empty() => div()
                            .flex_1()
                            .text_size(ui::text_base())
                            .text_color(theme.muted_foreground)
                            .child("Add {{name}} or {{name:default}} to the prompt to get a fill-in field."),
                        None => div().flex_1(),
                    })
                    .child(
                        ui::pill("copy-prompt")
                            .primary()
                            .icon(if copied { IconName::Check } else { IconName::Copy })
                            .label(if copied { "Copied" } else { "Copy filled prompt" })
                            .on_click(cx.listener(|this, _, _, cx| this.copy_prompt(cx))),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod install_tests {
    use super::install_command;

    #[test]
    fn shadcn_commands_per_package_manager() {
        assert_eq!(install_command("bun", "@beui/number-ticker"), "bunx --bun shadcn@latest add @beui/number-ticker");
        assert_eq!(install_command("npm", "@beui/x"), "npx shadcn@latest add @beui/x");
        assert_eq!(install_command("pnpm", "@beui/x"), "pnpm dlx shadcn@latest add @beui/x");
        assert_eq!(install_command("yarn", "https://r.dev/x.json"), "yarn dlx shadcn@latest add https://r.dev/x.json");
    }
}
