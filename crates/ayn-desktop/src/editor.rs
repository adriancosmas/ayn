//! Item view: one editor per record, with fields that depend on the kind.
//! Edits save automatically 400ms after the last keystroke.

use std::collections::HashMap;
use std::path::PathBuf;
use std::cell::RefCell;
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
        icon_path: Option<PathBuf>,
        fetch: Fetch,
        fetched_url: String,
    },
    Snippet {
        description: Entity<InputState>,
        files: Vec<FileFields>,
        active: usize,
    },
    Prompt {
        description: Entity<InputState>,
        body: Entity<EditorState>,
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
    save_error: Option<SharedString>,
    copied: Option<usize>,
    /// Delete confirmation dialog is showing.
    confirm_delete: bool,
    /// Fetched page title waiting for a window to apply it.
    pending_title: Option<String>,
    save_task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

type TagBox = ComboboxState<Vec<SharedString>>;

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
                    icon_path,
                    fetch: Fetch::Idle,
                    fetched_url: if b.title.is_some() { b.url.clone() } else { String::new() },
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
                Fields::Snippet { description, files, active: 0 }
            }
            Item::Prompt(p) => {
                let description = text_input("When to use it", &p.description, window, cx);
                let body = code_editor("markdown", &p.body, window, cx);
                body.update(cx, |s, cx| s.set_line_number(false, window, cx));
                subs.push(cx.subscribe_in(&description, window, Self::on_change));
                subs.push(cx.subscribe_in(&body, window, Self::on_prompt_body));
                Fields::Prompt { description, body, vars: Vec::new(), error: None }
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
            save_error: None,
            copied: None,
            confirm_delete: false,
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
        if matches!(&this.last_saved, Item::Bookmark(b) if b.title.is_none() && !b.url.is_empty()) {
            this.fetch_meta(false, cx);
        }
        this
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

    fn on_prompt_body(
        &mut self,
        state: &Entity<EditorState>,
        ev: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(ev, InputEvent::Change) {
            self.sync_prompt_vars(window, cx);
        }
        self.on_change(state, ev, window, cx);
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
        let src = value(body, cx);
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
            Fields::Bookmark { url, note, favicon, .. } => Item::Bookmark(Bookmark {
                url: value(url, cx).trim().to_owned(),
                title: (!title.is_empty()).then_some(title),
                favicon: favicon.clone(),
                note: value(note, cx),
                tags: tag_list.clone(),
            }),
            Fields::Snippet { description, files, .. } => {
                let slug = match &self.last_saved {
                    Item::Snippet(s) => s.slug.clone(),
                    _ => None,
                };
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
                body: value(body, cx),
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
        let Fields::Bookmark { fetch, favicon, icon_path, .. } = &mut self.fields else { return };
        match result {
            Ok(meta) => {
                *fetch = Fetch::Idle;
                // Fill the title only if the user has not typed one.
                if let Some(t) = meta.title.filter(|_| value(&title_state, cx).is_empty()) {
                    self.pending_title = Some(t);
                }
                *icon_path = None;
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
        match prompt::render(&value(body, cx), &values) {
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
            let tag_width = if matches!(self.fields, Fields::Note { .. }) { px(720.) } else { px(560.) };
            v_flex()
                .size_full()
                .child(h_flex().gap_2().px_6().pt_5().child(title_input).child(delete))
                .child(div().px_6().pt_2().pb_4().max_w(tag_width).child(tags))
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
            // 45rem keeps lines readable on wide windows.
            .child(div().max_w(rems(45.)).child(blocks))
            .into_any_element()
    }

    fn render_tags(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.tags.clone();
        let known = self.known_tags.clone();
        let editor = cx.entity().downgrade();
        Combobox::new(&self.tags)
            .appearance(false)
            .placeholder("Add tags")
            .search_placeholder("Find or create a tag")
            // Selected tags as dot chips, then the add button; any click opens
            // the list to pick, remove or create tags.
            .render_trigger(|trigger, _, cx| {
                let theme = cx.theme().clone();
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .children(trigger.selection().iter().map(|(_, tag)| ui::tag_chip(tag.clone(), &theme)))
                    .child(
                        h_flex()
                            .h(px(26.))
                            .px_2p5()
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

        // Fixed 16px box so the row does not shift when the icon arrives.
        let icon = div().size_4().flex_none().map(|el| match icon_path {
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
                    .child(icon)
                    .child(div().flex_1().child(Input::new(url).aria_label("URL")))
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
        let Fields::Snippet { description, files, active } = &self.fields else { unreachable!() };
        let active = *active;
        let multi = files.len() > 1;

        let mut tabs = h_flex().gap_1();
        if multi {
            for (ix, f) in files.iter().enumerate() {
                let label = value(&f.path, cx);
                let label = if label.is_empty() { format!("File {}", ix + 1) } else { label };
                tabs = tabs.child(
                    ui::pill(("file", ix))
                        .ghost()
                        .label(label)
                        .selected(ix == active)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Fields::Snippet { active, .. } = &mut this.fields {
                                *active = ix;
                                cx.notify();
                            }
                        })),
                );
            }
        }
        tabs = tabs.child(
            ui::pill("add-file")
                .ghost()
                .icon(IconName::FilePlus)
                .label("Add file")
                .on_click(cx.listener(|this, _, window, cx| this.add_file(window, cx))),
        );

        let file = &files[active];
        let content = value(&file.content, cx);
        let copied = self.copied == Some(active);
        let file_bar = h_flex()
            .gap_2()
            .child(div().flex_1().child(Input::new(&file.path).aria_label("File path")))
            .child(div().w(rems(7.)).child(Input::new(&file.language).aria_label("Language")))
            .when(multi, |el| {
                el.child(
                    ui::icon_pill("remove-file")
                        .ghost()
                        .icon(IconName::X)
                        .tooltip("Remove this file")
                        .on_click(cx.listener(move |this, _, _, cx| this.remove_file(active, cx))),
                )
            })
            .child(
                ui::pill("copy")
                    .primary()
                    .icon(if copied { IconName::Check } else { IconName::Copy })
                    .label(if copied { "Copied" } else { "Copy" })
                    .on_click(cx.listener(move |this, _, _, cx| this.copy(active, content.clone(), cx))),
            );

        v_flex()
            .size_full()
            .px_6()
            .pb_4()
            .gap_3()
            .child(Input::new(description).aria_label("Description"))
            .child(tabs)
            .child(file_bar)
            .child(div().flex_1().min_h_0().child(Editor::new(&file.content).bordered(false).h_full()))
            .into_any_element()
    }

    fn render_prompt(&self, theme: &Theme, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Fields::Prompt { description, body, vars, error } = &self.fields else { unreachable!() };
        let copied = self.copied == Some(0);

        let form = if vars.is_empty() {
            div()
                .text_size(ui::text_base())
                .text_color(theme.muted_foreground)
                .child("Add {{name}} or {{name:default}} to the prompt to get a fill-in field here.")
                .into_any_element()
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
            .child(Input::new(description).aria_label("Description"))
            .child(div().flex_1().min_h(rems(8.)).child(Editor::new(body).bordered(false).h_full()))
            .child(form)
            .child(
                h_flex()
                    .gap_3()
                    .justify_end()
                    .when_some(error.clone(), |el, err| {
                        el.child(div().flex_1().text_size(ui::text_base()).text_color(theme.danger).child(err))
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
