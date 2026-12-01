//! Notion-style note editor.
//!
//! A note is a list of blocks (paragraph, headings, lists, to-do, quote, code,
//! divider), each edited in place and styled as it will read; there is no
//! separate preview. Markdown is only the storage format:
//!
//! - typing a Markdown prefix (`# `, `- `, `1. `, `[] `, `> `, ``` ``` ```, `---`)
//!   at the start of a paragraph turns it into that block;
//! - `/` at the start of an empty block opens a block menu;
//! - Enter starts a new block (Shift+Enter breaks the line), Backspace at the
//!   start of a block turns it back into a paragraph or joins it to the one
//!   above, Up/Down at the first/last line move between blocks.

use std::collections::HashMap;

use std::time::Duration;

use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::combobox::{Combobox, ComboboxEvent, ComboboxState};
use gpui_kit::component::input::{
    Backspace, Editor, EditorState, Enter, Escape, IndentInline, InputEvent, MoveDown, MoveUp, Paste, Position,
    Textarea, TextareaState,
};
use gpui_kit::component::{ActiveTheme, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::ui;
use crate::ui::IconName;

// ===========================================================================
// Model: Markdown <-> blocks (no GPUI; unit-tested)
// ===========================================================================

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlockKind {
    Paragraph,
    Heading(u8),
    Bullet,
    Numbered,
    Todo(bool),
    Quote,
    Code(String),
    Divider,
    /// Picture; the path is relative to the data folder (or absolute).
    Image(String),
}

impl BlockKind {
    fn is_list(&self) -> bool {
        matches!(self, Self::Bullet | Self::Numbered | Self::Todo(_))
    }

    /// Kind for the block Enter creates after this one.
    fn continued(&self) -> Self {
        match self {
            Self::Bullet => Self::Bullet,
            Self::Numbered => Self::Numbered,
            Self::Todo(_) => Self::Todo(false),
            _ => Self::Paragraph,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockData {
    pub kind: BlockKind,
    pub text: String,
}

impl BlockData {
    fn new(kind: BlockKind, text: impl Into<String>) -> Self {
        Self { kind, text: text.into() }
    }
}

/// Split a line into its list/heading/quote kind and the text after the marker.
fn line_kind(line: &str) -> Option<(BlockKind, &str)> {
    let t = line.trim_start();
    // Saving trims trailing spaces, so empty items arrive without one.
    match t.trim_end() {
        ">" => return Some((BlockKind::Quote, "")),
        "- [ ]" | "* [ ]" => return Some((BlockKind::Todo(false), "")),
        "- [x]" | "- [X]" | "* [x]" => return Some((BlockKind::Todo(true), "")),
        "-" | "*" => return Some((BlockKind::Bullet, "")),
        _ => {}
    }
    for (prefix, kind) in [
        ("### ", BlockKind::Heading(3)),
        ("## ", BlockKind::Heading(2)),
        ("# ", BlockKind::Heading(1)),
        ("- [ ] ", BlockKind::Todo(false)),
        ("* [ ] ", BlockKind::Todo(false)),
        ("- [x] ", BlockKind::Todo(true)),
        ("- [X] ", BlockKind::Todo(true)),
        ("* [x] ", BlockKind::Todo(true)),
        ("- ", BlockKind::Bullet),
        ("* ", BlockKind::Bullet),
        ("+ ", BlockKind::Bullet),
        ("> ", BlockKind::Quote),
    ] {
        if let Some(rest) = t.strip_prefix(prefix) {
            return Some((kind, rest));
        }
    }
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 && t[digits..].starts_with(". ") {
        return Some((BlockKind::Numbered, &t[digits + 2..]));
    }
    None
}

/// Path of a line that is only a Markdown image: `![alt](path)`.
fn image_line(line: &str) -> Option<String> {
    let t = line.trim();
    let inner = t.strip_prefix("![")?.strip_suffix(')')?;
    let (_, path) = inner.split_once("](")?;
    (!path.trim().is_empty()).then(|| path.trim().to_owned())
}

fn is_divider(line: &str) -> bool {
    matches!(line.trim(), "---" | "***" | "___")
}

pub fn parse(md: &str) -> Vec<BlockData> {
    let mut out: Vec<BlockData> = Vec::new();
    let mut lines = md.lines().peekable();
    while let Some(line) = lines.next() {
        if line.trim().is_empty() {
            continue;
        }
        if let Some(lang) = line.trim_start().strip_prefix("```") {
            let mut body = Vec::new();
            for l in lines.by_ref() {
                if l.trim_start().starts_with("```") {
                    break;
                }
                body.push(l);
            }
            out.push(BlockData::new(BlockKind::Code(lang.trim().to_owned()), body.join("\n")));
            continue;
        }
        if let Some(path) = image_line(line) {
            out.push(BlockData::new(BlockKind::Image(path), ""));
            continue;
        }
        if is_divider(line) {
            out.push(BlockData::new(BlockKind::Divider, ""));
            continue;
        }
        if let Some((kind, rest)) = line_kind(line) {
            // Consecutive quote lines form one quote block.
            if kind == BlockKind::Quote
                && let Some(prev) = out.last_mut()
                && prev.kind == BlockKind::Quote
                && !md.is_empty()
            {
                prev.text.push('\n');
                prev.text.push_str(rest);
                continue;
            }
            out.push(BlockData::new(kind, rest));
            continue;
        }
        // Plain lines until a blank line or a marked line form one paragraph.
        let mut text = line.trim_end().to_owned();
        while let Some(next) = lines.peek() {
            if next.trim().is_empty()
                || line_kind(next).is_some()
                || is_divider(next)
                || image_line(next).is_some()
                || next.trim_start().starts_with("```")
            {
                break;
            }
            text.push('\n');
            text.push_str(next.trim_end());
            lines.next();
        }
        out.push(BlockData::new(BlockKind::Paragraph, text));
    }
    if out.is_empty() {
        out.push(BlockData::new(BlockKind::Paragraph, ""));
    }
    out
}

pub fn to_markdown(blocks: &[BlockData]) -> String {
    let mut out = String::new();
    let mut number = 0;
    for (i, b) in blocks.iter().enumerate() {
        if i > 0 {
            let prev = &blocks[i - 1].kind;
            out.push_str(if prev.is_list() && b.kind.is_list() { "\n" } else { "\n\n" });
        }
        number = if b.kind == BlockKind::Numbered { number + 1 } else { 0 };
        match &b.kind {
            BlockKind::Paragraph => out.push_str(&b.text),
            BlockKind::Heading(n) => {
                out.push_str(&"#".repeat(*n as usize));
                out.push(' ');
                out.push_str(&b.text);
            }
            BlockKind::Bullet => out.push_str(&format!("- {}", b.text)),
            BlockKind::Numbered => out.push_str(&format!("{number}. {}", b.text)),
            BlockKind::Todo(done) => {
                out.push_str(if *done { "- [x] " } else { "- [ ] " });
                out.push_str(&b.text);
            }
            BlockKind::Quote => {
                let quoted: Vec<String> = b.text.split('\n').map(|l| format!("> {l}")).collect();
                out.push_str(&quoted.join("\n"));
            }
            BlockKind::Code(lang) => out.push_str(&format!("```{lang}\n{}\n```", b.text)),
            BlockKind::Divider => out.push_str("---"),
            BlockKind::Image(path) => out.push_str(&format!("![]({path})")),
        }
    }
    out.trim_end().to_owned()
}

/// Markdown typed at the start of a block: the kind it becomes and the text
/// left after the marker. Only paragraphs (and bullets, for `[ ] `) convert.
pub fn shortcut<'a>(kind: &BlockKind, text: &'a str) -> Option<(BlockKind, &'a str)> {
    if *kind == BlockKind::Bullet {
        for (p, k) in [("[] ", BlockKind::Todo(false)), ("[ ] ", BlockKind::Todo(false)), ("[x] ", BlockKind::Todo(true))] {
            if let Some(rest) = text.strip_prefix(p) {
                return Some((k, rest));
            }
        }
        return None;
    }
    if *kind != BlockKind::Paragraph {
        return None;
    }
    match text {
        "```" => return Some((BlockKind::Code(String::new()), "")),
        "---" => return Some((BlockKind::Divider, "")),
        _ => {}
    }
    for (p, k) in [("[] ", BlockKind::Todo(false)), ("[ ] ", BlockKind::Todo(false)), ("[x] ", BlockKind::Todo(true))] {
        if let Some(rest) = text.strip_prefix(p) {
            return Some((k, rest));
        }
    }
    // Only at the very start: "a - b" stays a paragraph.
    line_kind(text).filter(|_| !text.starts_with(char::is_whitespace))
}

/// Languages a code block can pick, as (menu label, fence tag). The tag is
/// what the highlighter and the Markdown fence use; `""` means detect it.
const LANGUAGES: &[(&str, &str)] = &[
    ("Auto detect", ""),
    ("Plain text", "text"),
    ("Bash", "bash"),
    ("CSS", "css"),
    ("Go", "go"),
    ("HTML", "html"),
    ("JavaScript", "javascript"),
    ("JSON", "json"),
    ("Markdown", "markdown"),
    ("Python", "python"),
    ("Rust", "rust"),
    ("SQL", "sql"),
    ("TOML", "toml"),
    ("TSX", "tsx"),
    ("TypeScript", "typescript"),
    ("YAML", "yaml"),
];

/// Fence tags people write by hand, mapped to the tag in [`LANGUAGES`].
fn canonical(lang: &str) -> String {
    let l = lang.trim().to_lowercase();
    match l.as_str() {
        "sh" | "shell" | "zsh" => "bash",
        "js" | "jsx" => "javascript",
        "ts" => "typescript",
        "py" => "python",
        "rs" => "rust",
        "yml" => "yaml",
        "md" => "markdown",
        "golang" => "go",
        "plaintext" | "txt" | "plain" => "text",
        other => other,
    }
    .to_owned()
}

/// Menu label for a fence tag.
fn language_label(tag: &str) -> String {
    LANGUAGES.iter().find(|l| l.1 == tag).map(|l| l.0.to_owned()).unwrap_or_else(|| tag.to_owned())
}

/// Guess the language of a snippet from its content. Cheap keyword rules, in
/// order of how specific they are; `None` means plain text.
pub fn detect(code: &str) -> Option<&'static str> {
    let t = code.trim();
    if t.is_empty() {
        return None;
    }
    let has = |p: &str| t.contains(p);
    let first = t.lines().next().unwrap_or("");
    let lines: Vec<&str> = t.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let starts = |p: &str| lines.iter().any(|l| l.starts_with(p));

    if first.starts_with("#!") || starts("$ ") || starts("sudo ") || starts("npm ") || starts("cargo ")
        || starts("git ") || starts("echo ") || starts("cd ") || starts("apt ") || starts("brew ")
    {
        return Some("bash");
    }
    if (t.starts_with('{') || t.starts_with('[')) && has("\"") && (t.ends_with('}') || t.ends_with(']')) && !has(";") {
        return Some("json");
    }
    let jsx = has("</") || has("/>");
    if jsx && (has("import ") || has("const ") || has("=>") || has("return (") || has("function ")) {
        return Some("tsx");
    }
    if starts("<!DOCTYPE") || starts("<html") || (t.starts_with('<') && jsx) || has("<div") || has("<span") {
        return Some("html");
    }
    if has("fn ") && (has("let ") || has("->") || has("::") || has("impl ") || has("pub "))
        || has("use std::") || has("let mut ") || has("#[derive")
    {
        return Some("rust");
    }
    if starts("package ") || (has("func ") && (has(":=") || has("fmt."))) {
        return Some("go");
    }
    if starts("def ") || starts("elif ") || starts("from ") && has(" import ") || has("print(") && !has(";")
        || starts("import ") && !has(" from ") && !has(";") || has("self.") && has("):")
    {
        return Some("python");
    }
    let up = t.to_uppercase();
    if (up.contains("SELECT ") && up.contains(" FROM ")) || up.contains("INSERT INTO ") || up.contains("CREATE TABLE")
        || up.contains("UPDATE ") && up.contains(" SET ")
    {
        return Some("sql");
    }
    if has(": string") || has(": number") || has(": boolean") || starts("interface ") || starts("type ") && has(" = ")
        || has(" as const") || has("<T>")
    {
        return Some("typescript");
    }
    if has("const ") || has("let ") || has("function ") || has("=>") || has("console.") || has("require(")
        || starts("import ") || starts("export ")
    {
        return Some("javascript");
    }
    if has("{") && has("}") && lines.iter().any(|l| l.ends_with(';') && l.contains(':')) && !has("(") {
        return Some("css");
    }
    if lines.iter().any(|l| l.starts_with('[') && l.ends_with(']')) && lines.iter().any(|l| l.contains(" = ")) {
        return Some("toml");
    }
    if lines.len() > 1 && lines.iter().all(|l| l.starts_with("- ") || l.starts_with('#') || l.contains(": ") || l.ends_with(':')) {
        return Some("yaml");
    }
    if starts("# ") || starts("## ") || starts("```") {
        return Some("markdown");
    }
    None
}

/// `/` command: (key, label, block it creates).
type Command = (&'static str, &'static str, fn() -> BlockKind);

const COMMANDS: &[Command] = &[
    ("text", "Text", || BlockKind::Paragraph),
    ("h1", "Heading 1", || BlockKind::Heading(1)),
    ("h2", "Heading 2", || BlockKind::Heading(2)),
    ("h3", "Heading 3", || BlockKind::Heading(3)),
    ("list", "Bulleted list", || BlockKind::Bullet),
    ("numbered", "Numbered list", || BlockKind::Numbered),
    ("todo", "To-do", || BlockKind::Todo(false)),
    ("quote", "Quote", || BlockKind::Quote),
    ("code", "Code", || BlockKind::Code(String::new())),
    ("divider", "Divider", || BlockKind::Divider),
    ("image", "Image", || BlockKind::Image(String::new())),
];

/// Commands matching the text typed after `/`.
fn commands(query: &str) -> Vec<usize> {
    let q = query.to_lowercase();
    COMMANDS
        .iter()
        .enumerate()
        .filter(|(_, (key, label, _))| key.starts_with(&q) || label.to_lowercase().contains(&q))
        .map(|(i, _)| i)
        .collect()
}

/// The `/query` a block's text is, if it is one.
fn slash_query(text: &str) -> Option<&str> {
    let q = text.strip_prefix('/')?;
    q.chars().all(char::is_alphanumeric).then_some(q)
}

// ===========================================================================
// View
// ===========================================================================

pub enum NoteBlocksEvent {
    Changed,
}

enum Input {
    Text(Entity<TextareaState>),
    Code(Entity<EditorState>),
    None,
}

struct Block {
    id: usize,
    kind: BlockKind,
    input: Input,
    /// Language menu of a code block.
    lang: Option<Entity<ComboboxState<Vec<SharedString>>>>,
    /// Highlighter language last applied to a code block.
    applied: String,
}

/// Drag payload: the id of the block being moved by its grip.
#[derive(Clone, Copy)]
struct BlockDrag(usize);

struct DragGhost;

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        h_flex()
            .h(px(ui::BTN_H))
            .px_3()
            .gap_2()
            .rounded(px(999.))
            .bg(theme.popover)
            .text_color(theme.muted_foreground)
            .shadow_lg()
            .child(Icon::new(IconName::Grip))
            .child("Move block")
    }
}

struct Slash {
    block: usize,
    selected: usize,
}

pub struct NoteBlocks {
    blocks: Vec<Block>,
    next_id: usize,
    slash: Option<Slash>,
    subs: HashMap<usize, Vec<Subscription>>,
    /// The note's scroll area (owned by the item panel). A plain scrolling
    /// div does not follow the caret, so the editor scrolls it itself.
    scroll: ScrollHandle,
    /// Block to bring into view after the next layout.
    reveal: Option<usize>,
    /// Long code blocks the user unfolded ("Show code").
    code_open: std::collections::HashSet<usize>,
    /// Code block whose Copy button shows "Copied".
    copied: Option<usize>,
}

impl EventEmitter<NoteBlocksEvent> for NoteBlocks {}

/// Line height of the monospace code editor.
const CODE_LINE_H: f32 = 20.;

/// Height of one text row in a block (text field padding included).
const ROW_H: f32 = 36.;

const EMPTY_HINT: &str = "Write, or type / for headings, lists, to-dos and code";

/// Highlighter language for a code block: its own tag, else what the code looks like.
fn initial_language(tag: &str, text: &str) -> String {
    let tag = canonical(tag);
    if tag.is_empty() { detect(text).unwrap_or("text").to_owned() } else { tag }
}

fn utf16_len(s: &str) -> u32 {
    s.encode_utf16().count() as u32
}

/// Position of the end of `text`.
fn end_position(text: &str) -> Position {
    let line = text.matches('\n').count() as u32;
    let last = text.rsplit('\n').next().unwrap_or("");
    Position { line, character: utf16_len(last) }
}

impl NoteBlocks {
    pub fn new(markdown: &str, scroll: ScrollHandle, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this =
            Self {
                blocks: Vec::new(),
                next_id: 0,
                slash: None,
                subs: HashMap::new(),
                scroll,
                reveal: None,
                copied: None,
                code_open: Default::default(),
            };
        for data in parse(markdown) {
            let block = this.make_block(data, window, cx);
            this.blocks.push(block);
        }
        this.refresh_hint(window, cx);
        this
    }

    pub fn markdown(&self, cx: &App) -> String {
        to_markdown(&self.blocks.iter().map(|b| BlockData::new(b.kind.clone(), self.text(b, cx))).collect::<Vec<_>>())
    }

    fn text(&self, b: &Block, cx: &App) -> String {
        match &b.input {
            Input::Text(s) => s.read(cx).value().to_string(),
            Input::Code(s) => s.read(cx).value().to_string(),
            Input::None => String::new(),
        }
    }

    fn index(&self, id: usize) -> Option<usize> {
        self.blocks.iter().position(|b| b.id == id)
    }

    fn make_block(&mut self, data: BlockData, window: &mut Window, cx: &mut Context<Self>) -> Block {
        let id = self.next_id;
        self.next_id += 1;
        self.build(id, data, window, cx)
    }

    /// Build the input for a block with a known id (subscriptions keyed by it).
    fn build(&mut self, id: usize, data: BlockData, window: &mut Window, cx: &mut Context<Self>) -> Block {
        let mut lang_for_block = None;
        let mut applied_for_block = String::new();
        let input = match &data.kind {
            BlockKind::Divider | BlockKind::Image(_) => Input::None,
            BlockKind::Code(lang) => {
                let (lang, text) = (lang.clone(), data.text.clone());
                let state = cx.new(|cx| {
                    EditorState::new(window, cx)
                        .language(initial_language(&lang, &text))
                        .line_number(false)
                        .soft_wrap(true)
                        .default_value(text)
                });
                let sub = cx.subscribe_in(&state, window, move |this, _, ev: &InputEvent, _, cx| {
                    if matches!(ev, InputEvent::Change) {
                        this.refresh_code_language(id, cx);
                        cx.emit(NoteBlocksEvent::Changed);
                    }
                });
                let tag = match &data.kind {
                    BlockKind::Code(l) => canonical(l),
                    _ => String::new(),
                };
                let items: Vec<SharedString> = LANGUAGES.iter().map(|l| SharedString::from(l.0)).collect();
                let current = SharedString::from(language_label(&tag));
                let menu = cx.new(|cx| {
                    let mut m = ComboboxState::new(items, Vec::new(), window, cx).searchable(true);
                    m.set_selected_values(&[current], window, cx);
                    m
                });
                let lang_sub = cx.subscribe_in(
                    &menu,
                    window,
                    move |this, _, ev: &ComboboxEvent<Vec<SharedString>>, _, cx| {
                        if let ComboboxEvent::Change(values) = ev
                            && let Some(label) = values.first()
                        {
                            let tag = LANGUAGES.iter().find(|l| l.0 == label.as_ref()).map(|l| l.1).unwrap_or("");
                            this.set_code_language(id, tag.to_owned(), cx);
                        }
                    },
                );
                self.subs.insert(id, vec![sub, lang_sub]);
                lang_for_block = Some(menu);
                applied_for_block = if tag.is_empty() {
                    detect(&data.text).unwrap_or("text").to_owned()
                } else {
                    tag
                };
                Input::Code(state)
            }
            _ => {
                let text = data.text.clone();
                let state = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 400).default_value(text));
                let sub = cx.subscribe_in(&state, window, move |this, _, ev: &InputEvent, window, cx| {
                    this.on_input(id, ev, window, cx)
                });
                self.subs.insert(id, vec![sub]);
                Input::Text(state)
            }
        };
        Block { id, kind: data.kind, input, lang: lang_for_block, applied: applied_for_block }
    }

    /// Placeholder only on a lone empty block, so an empty note says what to do.
    fn refresh_hint(&self, window: &mut Window, cx: &mut Context<Self>) {
        let lone = self.blocks.len() == 1;
        for b in &self.blocks {
            if let Input::Text(s) = &b.input {
                let hint = if lone && b.kind == BlockKind::Paragraph { EMPTY_HINT } else { "" };
                s.update(cx, |s, cx| s.set_placeholder(hint, window, cx));
            }
        }
    }

    fn on_input(&mut self, id: usize, ev: &InputEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(ev, InputEvent::Change) {
            return;
        }
        let Some(ix) = self.index(id) else { return };
        let text = self.text(&self.blocks[ix], cx);
        // Keep the block being typed in on screen as it grows.
        self.reveal = Some(id);

        // Slash menu follows the text while it reads `/word`.
        match slash_query(&text) {
            Some(q) if !commands(q).is_empty() => {
                let keep = self.slash.as_ref().filter(|s| s.block == id).map(|s| s.selected).unwrap_or(0);
                self.slash = Some(Slash { block: id, selected: keep.min(commands(q).len() - 1) });
            }
            _ => {
                if self.slash.as_ref().is_some_and(|s| s.block == id) {
                    self.slash = None;
                }
            }
        }

        if let Some((kind, rest)) = shortcut(&self.blocks[ix].kind, &text) {
            let rest = rest.to_owned();
            self.convert(id, kind, rest, window, cx);
        }
        cx.emit(NoteBlocksEvent::Changed);
        cx.notify();
    }

    /// Change a block's kind, keeping `text`, and focus it at the end.
    fn convert(&mut self, id: usize, kind: BlockKind, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.index(id) else { return };
        self.slash = None;
        let needs_new_input = matches!(kind, BlockKind::Code(_) | BlockKind::Divider | BlockKind::Image(_))
            || !matches!(self.blocks[ix].input, Input::Text(_));
        if needs_new_input {
            self.subs.remove(&id);
            let block = self.build(id, BlockData::new(kind.clone(), text.clone()), window, cx);
            self.blocks[ix] = block;
            if matches!(kind, BlockKind::Divider | BlockKind::Image(_)) {
                // A divider or picture is not editable: continue in a paragraph below it.
                let para = self.make_block(BlockData::new(BlockKind::Paragraph, ""), window, cx);
                let pid = para.id;
                self.blocks.insert(ix + 1, para);
                self.focus_new(pid, false, window, cx);
            } else {
                self.focus_new(id, true, window, cx);
            }
        } else {
            self.blocks[ix].kind = kind;
            if let Input::Text(s) = &self.blocks[ix].input {
                let pos = end_position(&text);
                s.update(cx, |s, cx| {
                    s.set_value(text, window, cx);
                    s.set_cursor_position(pos, window, cx);
                });
            }
        }
        self.refresh_hint(window, cx);
        cx.emit(NoteBlocksEvent::Changed);
        cx.notify();
    }

    fn focus_block(&mut self, id: usize, at_end: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.index(id) else { return };
        self.reveal = Some(id);
        cx.notify();
        let text = self.text(&self.blocks[ix], cx);
        let pos = if at_end { end_position(&text) } else { Position { line: 0, character: 0 } };
        match &self.blocks[ix].input {
            Input::Text(s) => s.update(cx, |s, cx| {
                s.focus(window, cx);
                s.set_cursor_position(pos, window, cx);
            }),
            Input::Code(s) => s.update(cx, |s, cx| {
                s.focus(window, cx);
                s.set_cursor_position(pos, window, cx);
            }),
            Input::None => {}
        }
    }

    /// Focus a block created in this update. Its text field has not been laid
    /// out yet, and placing the caret now would scroll the note to the top, so
    /// wait one frame.
    fn focus_new(&mut self, id: usize, at_end: bool, window: &mut Window, cx: &mut Context<Self>) {
        cx.on_next_frame(window, move |this, window, cx| this.focus_block(id, at_end, window, cx));
    }

    /// Focus the nearest editable block before/after `ix`.
    fn focus_neighbor(&mut self, ix: usize, forward: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let range: Box<dyn Iterator<Item = usize>> =
            if forward { Box::new(ix + 1..self.blocks.len()) } else { Box::new((0..ix).rev()) };
        for j in range {
            if !matches!(self.blocks[j].input, Input::None) {
                self.focus_block(self.blocks[j].id, !forward, window, cx);
                return true;
            }
        }
        false
    }

    fn cursor_state(&self, ix: usize, cx: &App) -> Option<(usize, Position, bool, String)> {
        let text = self.text(&self.blocks[ix], cx);
        match &self.blocks[ix].input {
            Input::Text(s) => {
                let s = s.read(cx);
                Some((s.cursor(), s.cursor_position(), s.selected_range().is_empty(), text))
            }
            Input::Code(s) => {
                let s = s.read(cx);
                Some((s.cursor(), s.cursor_position(), s.selected_range().is_empty(), text))
            }
            Input::None => None,
        }
    }

    // ---- key handling (captured before the text field sees the key) --------

    fn on_enter(&mut self, id: usize, shift: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(slash) = self.slash.as_ref().filter(|s| s.block == id) {
            let selected = slash.selected;
            self.apply_slash(id, selected, window, cx);
            return true;
        }
        let Some(ix) = self.index(id) else { return false };
        if shift || matches!(self.blocks[ix].kind, BlockKind::Code(_)) {
            return false; // line break inside the block
        }
        let Some((cursor, _, _, text)) = self.cursor_state(ix, cx) else { return false };
        let kind = self.blocks[ix].kind.clone();

        // Enter on an empty list item leaves the list.
        if text.is_empty() && kind.is_list() {
            self.convert(id, BlockKind::Paragraph, String::new(), window, cx);
            return true;
        }

        let cursor = cursor.min(text.len());
        let (left, right) = text.split_at(cursor);
        let (left, right) = (left.to_owned(), right.to_owned());
        if let Input::Text(s) = &self.blocks[ix].input {
            s.update(cx, |s, cx| s.set_value(left, window, cx));
        }
        let block = self.make_block(BlockData::new(kind.continued(), right), window, cx);
        let new_id = block.id;
        self.blocks.insert(ix + 1, block);
        self.focus_new(new_id, false, window, cx);
        self.refresh_hint(window, cx);
        cx.emit(NoteBlocksEvent::Changed);
        cx.notify();
        true
    }

    fn on_backspace(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(ix) = self.index(id) else { return false };
        let Some((cursor, _, empty_sel, text)) = self.cursor_state(ix, cx) else { return false };
        if cursor != 0 || !empty_sel {
            return false;
        }
        let kind = self.blocks[ix].kind.clone();
        if kind != BlockKind::Paragraph {
            // First Backspace turns a styled block back into text.
            if matches!(kind, BlockKind::Code(_)) && !text.is_empty() {
                return false;
            }
            self.convert(id, BlockKind::Paragraph, text, window, cx);
            return true;
        }
        if ix == 0 {
            return false;
        }
        let prev = &self.blocks[ix - 1];
        match (&prev.kind, &prev.input) {
            (BlockKind::Divider | BlockKind::Image(_), _) => {
                let pid = prev.id;
                self.subs.remove(&pid);
                self.blocks.remove(ix - 1);
            }
            (_, Input::Text(prev_state)) => {
                let prev_state = prev_state.clone();
                let prev_text = prev_state.read(cx).value().to_string();
                let join = end_position(&prev_text);
                let merged = format!("{prev_text}{text}");
                prev_state.update(cx, |s, cx| {
                    s.set_value(merged, window, cx);
                    s.focus(window, cx);
                    s.set_cursor_position(join, window, cx);
                });
                self.subs.remove(&id);
                self.blocks.remove(ix);
            }
            _ => {
                // Code above: move into it, do not merge.
                self.focus_neighbor(ix, false, window, cx);
            }
        }
        self.refresh_hint(window, cx);
        cx.emit(NoteBlocksEvent::Changed);
        cx.notify();
        true
    }

    fn on_arrow(&mut self, id: usize, down: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.slash.as_ref().is_some_and(|s| s.block == id) {
            let Some(ix) = self.index(id) else { return false };
            let text = self.text(&self.blocks[ix], cx);
            let n = slash_query(&text).map(|q| commands(q).len()).unwrap_or(0).max(1);
            if let Some(slash) = self.slash.as_mut() {
                slash.selected = if down { (slash.selected + 1) % n } else { (slash.selected + n - 1) % n };
            }
            cx.notify();
            return true;
        }
        let Some(ix) = self.index(id) else { return false };
        let Some((_, pos, _, text)) = self.cursor_state(ix, cx) else { return false };
        let last_line = text.matches('\n').count() as u32;
        let at_edge = if down { pos.line >= last_line } else { pos.line == 0 };
        at_edge && self.focus_neighbor(ix, down, window, cx)
    }

    fn apply_slash(&mut self, id: usize, selected: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.index(id) else { return };
        let text = self.text(&self.blocks[ix], cx);
        let matches = commands(slash_query(&text).unwrap_or(""));
        let Some(&cmd) = matches.get(selected) else { return };
        let kind = (COMMANDS[cmd].2)();
        if matches!(kind, BlockKind::Image(_)) {
            self.pick_image(id, window, cx);
            return;
        }
        self.convert(id, kind, String::new(), window, cx);
    }

    /// Focus the first editable block (Enter in the title lands here).
    pub fn focus_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.blocks.first().map(|b| b.id) {
            self.focus_block(id, true, window, cx);
        }
    }

    /// Put a picture after block `id`; an empty paragraph is turned into it.
    fn insert_image_after(&mut self, id: usize, rel: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.index(id) else { return };
        let empty_paragraph = self.blocks[ix].kind == BlockKind::Paragraph && self.text(&self.blocks[ix], cx).is_empty();
        if empty_paragraph {
            self.convert(id, BlockKind::Image(rel), String::new(), window, cx);
            return;
        }
        let picture = self.make_block(BlockData::new(BlockKind::Image(rel), ""), window, cx);
        let para = self.make_block(BlockData::new(BlockKind::Paragraph, ""), window, cx);
        let pid = para.id;
        self.blocks.insert(ix + 1, para);
        self.blocks.insert(ix + 1, picture);
        self.focus_new(pid, false, window, cx);
        cx.emit(NoteBlocksEvent::Changed);
        cx.notify();
    }

    /// Paste: a copied picture (or picture file) becomes an image block.
    /// Returns false when the clipboard holds no picture, so text pastes as usual.
    fn paste_image(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(item) = cx.read_from_clipboard() else { return false };
        for entry in item.entries() {
            let saved = match entry {
                ClipboardEntry::Image(image) => {
                    let ext = match image.format {
                        ImageFormat::Png => "png",
                        ImageFormat::Jpeg => "jpg",
                        ImageFormat::Webp => "webp",
                        ImageFormat::Gif => "gif",
                        ImageFormat::Bmp => "bmp",
                        _ => continue,
                    };
                    crate::store::import_image_bytes(ext, &image.bytes)
                }
                ClipboardEntry::ExternalPaths(paths) => {
                    match paths.paths().iter().map(|p| crate::store::import_image(p)).find_map(Result::ok) {
                        Some(rel) => Ok(rel),
                        None => continue,
                    }
                }
                _ => continue,
            };
            match saved {
                Ok(rel) => {
                    self.insert_image_after(id, rel, window, cx);
                    return true;
                }
                Err(e) => eprintln!("image: {e:#}"),
            }
        }
        false
    }

    /// Picture files dropped on the note go at its end.
    fn drop_images(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        for path in paths.paths() {
            let Some(last) = self.blocks.last().map(|b| b.id) else { return };
            match crate::store::import_image(path) {
                Ok(rel) => self.insert_image_after(last, rel, window, cx),
                Err(e) => eprintln!("image: {e:#}"),
            }
        }
    }

    /// Ask for a picture file, copy it into the data folder and show it here.
    fn pick_image(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.slash = None;
        cx.notify();
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Insert image".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let Some(src) = paths.into_iter().next() else { return };
            match crate::store::import_image(&src) {
                Ok(rel) => {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.convert(id, BlockKind::Image(rel), String::new(), window, cx)
                    });
                }
                Err(e) => eprintln!("image: {e:#}"),
            }
        })
        .detach();
    }

    /// Clicking empty space below the blocks continues writing at the end.
    fn click_below(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let last_is_text = self
            .blocks
            .last()
            .is_some_and(|b| matches!(b.input, Input::Text(_)) && b.kind == BlockKind::Paragraph);
        if !last_is_text {
            let para = self.make_block(BlockData::new(BlockKind::Paragraph, ""), window, cx);
            let id = para.id;
            self.blocks.push(para);
            cx.notify();
            self.focus_new(id, true, window, cx);
            return;
        }
        let id = self.blocks.last().map(|b| b.id).unwrap_or(0);
        self.focus_block(id, true, window, cx);
    }

    /// The language menu changed: re-highlight and keep the fence tag.
    fn set_code_language(&mut self, id: usize, tag: String, cx: &mut Context<Self>) {
        let Some(ix) = self.index(id) else { return };
        if let BlockKind::Code(kind_lang) = &mut self.blocks[ix].kind {
            *kind_lang = tag;
        }
        self.refresh_code_language(id, cx);
        cx.emit(NoteBlocksEvent::Changed);
        cx.notify();
    }

    /// Apply the block's language (or the detected one) to its highlighter.
    fn refresh_code_language(&mut self, id: usize, cx: &mut Context<Self>) {
        let Some(ix) = self.index(id) else { return };
        let (BlockKind::Code(tag), Input::Code(state)) = (&self.blocks[ix].kind, &self.blocks[ix].input) else {
            return;
        };
        let wanted = initial_language(tag, &state.read(cx).value());
        if wanted == self.blocks[ix].applied {
            return;
        }
        state.update(cx, |s, cx| s.set_highlighter(wanted.clone(), cx));
        self.blocks[ix].applied = wanted;
        cx.notify();
    }

    fn copy_code(&mut self, id: usize, cx: &mut Context<Self>) {
        let Some(ix) = self.index(id) else { return };
        let text = self.text(&self.blocks[ix], cx);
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

    /// Drop `from` onto `onto`: the dragged block takes the target's place.
    fn move_block(&mut self, from: usize, onto: usize, cx: &mut Context<Self>) {
        let (Some(a), Some(b)) = (self.index(from), self.index(onto)) else { return };
        if a == b {
            return;
        }
        let block = self.blocks.remove(a);
        self.blocks.insert(b, block);
        cx.emit(NoteBlocksEvent::Changed);
        cx.notify();
    }

    fn toggle_todo(&mut self, id: usize, cx: &mut Context<Self>) {
        if let Some(ix) = self.index(id)
            && let BlockKind::Todo(done) = &mut self.blocks[ix].kind
        {
            *done = !*done;
            cx.emit(NoteBlocksEvent::Changed);
            cx.notify();
        }
    }
}

impl NoteBlocks {
    /// Called with the laid-out bounds of every block, in order.
    fn reveal_in(&mut self, bounds: &[Bounds<Pixels>], window: &mut Window) {
        let Some(id) = self.reveal.take() else { return };
        let (Some(ix), viewport) = (self.index(id), self.scroll.bounds()) else { return };
        let Some(block) = bounds.get(ix) else { return };
        let margin = px(24.);
        let offset = self.scroll.offset();
        let shift = if block.bottom() > viewport.bottom() - margin {
            -(block.bottom() - (viewport.bottom() - margin))
        } else if block.top() < viewport.top() + margin {
            (viewport.top() + margin) - block.top()
        } else {
            return;
        };
        let y = (offset.y + shift).min(px(0.));
        self.scroll.set_offset(point(offset.x, y));
        window.refresh();
    }
}

impl Render for NoteBlocks {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let this = cx.entity().downgrade();
        let mut list = v_flex().gap_1().on_children_prepainted(move |bounds, window, cx| {
            this.update(cx, |this, _| this.reveal_in(&bounds, window)).ok();
        });
        let mut number = 0;

        for b in &self.blocks {
            let id = b.id;
            number = if b.kind == BlockKind::Numbered { number + 1 } else { 0 };

            // Text style per kind (Zalando Sans, golden scale).
            let (size, weight, color) = match b.kind {
                BlockKind::Heading(level) => (ui::heading(level), FontWeight::BOLD, theme.foreground),
                BlockKind::Todo(true) | BlockKind::Quote => {
                    (ui::text_base(), FontWeight::NORMAL, theme.muted_foreground)
                }
                _ => (ui::text_base(), FontWeight::NORMAL, theme.foreground),
            };

            // Left gutter marker: bullet, number, checkbox or quote bar. Each sits
            // in a box one text row tall so it centres on the first line.
            let gutter = || h_flex().w(px(24.)).h(px(ROW_H)).flex_none().items_center();
            let marker: Option<AnyElement> = match &b.kind {
                BlockKind::Bullet => Some(
                    gutter().child(div().size(px(6.)).rounded_full().bg(theme.foreground)).into_any_element(),
                ),
                BlockKind::Numbered => Some(
                    gutter().text_color(theme.muted_foreground).child(format!("{number}.")).into_any_element(),
                ),
                BlockKind::Todo(done) => {
                    // Drawn here rather than the library Checkbox: its outline is a
                    // border, and the theme has no borders.
                    let done = *done;
                    Some(
                        gutter()
                            .child(
                                h_flex()
                                    .id(("todo", id))
                                    .size(px(16.))
                                    .justify_center()
                                    .rounded(px(4.))
                                    .cursor_pointer()
                                    .bg(if done { theme.primary } else { theme.muted })
                                    .when(done, |el| {
                                        el.text_color(theme.primary_foreground)
                                            .child(Icon::new(IconName::Check).size(px(12.)))
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_todo(id, cx))),
                            )
                            .into_any_element(),
                    )
                }
                BlockKind::Quote => Some(
                    div().w(px(3.)).flex_none().self_stretch().mr_2().rounded(px(2.)).bg(theme.muted).into_any_element(),
                ),
                _ => None,
            };

            let body: AnyElement = match &b.input {
                Input::Text(s) => div()
                    .flex_1()
                    .min_w_0()
                    .text_size(size)
                    .font_weight(weight)
                    .text_color(color)
                    .child(
                        Textarea::new(s)
                            .appearance(false)
                            .text_size(size)
                            .text_color(color)
                            // The input's fixed 20px line would clip a heading and
                            // shrink its caret.
                            .when(matches!(b.kind, BlockKind::Heading(_)), |t| t.line_height(relative(1.25))),
                    )
                    .into_any_element(),
                Input::Code(s) => {
                    let copied = self.copied == Some(id);
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .p_3()
                        .rounded(px(10.))
                        .bg(theme.muted)
                        .child(
                            h_flex()
                                .gap_2()
                                .child(div().flex_1().children(b.lang.as_ref().map(|menu| {
                                    let label = match &b.kind {
                                        BlockKind::Code(t) if !t.is_empty() => language_label(&canonical(t)),
                                        _ => match b.applied.as_str() {
                                            "text" => "Plain text".to_owned(),
                                            other => language_label(other),
                                        },
                                    };
                                    let muted = theme.muted_foreground;
                                    let hover = theme.accent;
                                    div().child(
                                        Combobox::new(menu)
                                            .appearance(false)
                                            .menu_width(px(200.))
                                            .search_placeholder("Search language")
                                            .render_trigger(move |_, _, _| {
                                                h_flex()
                                                    .h(px(28.))
                                                    .px_2()
                                                    .rounded(px(6.))
                                                    .cursor_pointer()
                                                    .text_size(rems(0.833))
                                                    .text_color(muted)
                                                    .hover(|s| s.bg(hover))
                                                    .child(label.clone())
                                            }),
                                    )
                                })))
                                .child(
                                    ui::pill(("copy-code", id))
                                        .ghost()
                                        .icon(if copied { IconName::Check } else { IconName::Copy })
                                        .label(if copied { "Copied" } else { "Copy" })
                                        .on_click(cx.listener(move |this, _, _, cx| this.copy_code(id, cx))),
                                ),
                        )
                        // Sized to its lines (the editor would otherwise scroll inside
                        // a fixed box); long code folds behind "Show code".
                        .map(|el| {
                            let lines = self.text(b, cx).matches('\n').count() + 1;
                            let foldable = lines > ui::FOLD_LINES;
                            let open = self.code_open.contains(&id);
                            let shown = if foldable && !open { ui::FOLD_LINES } else { lines };
                            el.child(
                                div()
                                    .relative()
                                    .child(Styled::h(
                                        Editor::new(s).bordered(false).appearance(false),
                                        px(CODE_LINE_H * shown as f32 + 12.),
                                    ))
                                    .when(foldable && !open, |el| {
                                        el.child(ui::fold_fade(
                                            theme.muted,
                                            ui::pill(("show-code", id))
                                                .h(px(30.))
                                                .text_size(rems(0.833))
                                                .label(format!("Show code ({lines} lines)"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.code_open.insert(id);
                                                    cx.notify();
                                                })),
                                        ))
                                    }),
                            )
                            .when(foldable && open, |el| {
                                el.child(
                                    h_flex().justify_center().child(
                                        ui::pill(("hide-code", id))
                                            .ghost()
                                            .h(px(30.))
                                            .text_size(rems(0.833))
                                            .label("Hide code")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.code_open.remove(&id);
                                                cx.notify();
                                            })),
                                    ),
                                )
                            })
                        })
                        .into_any_element()
                }
                Input::None => match &b.kind {
                    BlockKind::Image(path) => div()
                        .flex_1()
                        .min_w_0()
                        .py_2()
                        .child(
                            img(crate::store::image_path(path))
                                .w_full()
                                .max_h(px(520.))
                                .rounded(px(12.))
                                .object_fit(ObjectFit::Contain),
                        )
                        .into_any_element(),
                    _ => div().flex_1().py_3().child(div().h(px(1.)).bg(theme.muted)).into_any_element(),
                },
            };

            // The grip sits on the first line of its block.
            let grip_h = match &b.kind {
                BlockKind::Heading(level) => f32::from(ui::heading(*level).to_pixels(px(16.))) * 1.25 + 16.,
                BlockKind::Divider => 25.,
                _ => ROW_H,
            };

            let slash_menu = self.slash.as_ref().filter(|s| s.block == id).map(|slash| {
                let text = self.text(b, cx);
                let items = commands(slash_query(&text).unwrap_or(""));
                let selected = slash.selected;
                div().absolute().top_full().left(px(44.)).child(deferred(
                    v_flex()
                        .w(px(240.))
                        .p_1()
                        .rounded(px(12.))
                        .bg(theme.popover)
                        .shadow_lg()
                        .children(items.into_iter().enumerate().map(|(row, cmd)| {
                            let (key, label, _) = COMMANDS[cmd];
                            h_flex()
                                .id(("slash", row))
                                .h(px(ui::BTN_H))
                                .px_3()
                                .rounded(px(8.))
                                .cursor_pointer()
                                .text_size(ui::text_base())
                                .when(row == selected, |el| el.bg(theme.accent))
                                .hover(|s| s.bg(theme.accent))
                                .child(div().flex_1().child(label))
                                .child(div().text_size(ui::text_sm()).text_color(theme.muted_foreground).child(format!("/{key}")))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.apply_slash(id, row, window, cx);
                                    }),
                                )
                        })),
                ).with_priority(1))
            });

            list = list.child(
                h_flex()
                    .id(("block", id))
                    .group(SharedString::from(format!("block-{id}")))
                    .relative()
                    .w_full()
                    .items_start()
                    .drag_over::<BlockDrag>({
                        let hint = theme.accent.opacity(0.4);
                        move |style, _, _, _| style.bg(hint).rounded(px(8.))
                    })
                    .on_drop(cx.listener(move |this, drag: &BlockDrag, _, cx| this.move_block(drag.0, id, cx)))
                    .when(matches!(b.kind, BlockKind::Heading(1)), |el| el.mt_4())
                    .when(matches!(b.kind, BlockKind::Heading(2) | BlockKind::Heading(3)), |el| el.mt_2())
                    .capture_action(cx.listener(move |this, a: &Enter, window, cx| {
                        if this.on_enter(id, a.shift, window, cx) {
                            cx.stop_propagation();
                        }
                    }))
                    .capture_action(cx.listener(move |this, _: &Backspace, window, cx| {
                        if this.on_backspace(id, window, cx) {
                            cx.stop_propagation();
                        }
                    }))
                    .capture_action(cx.listener(move |this, _: &MoveUp, window, cx| {
                        if this.on_arrow(id, false, window, cx) {
                            cx.stop_propagation();
                        }
                    }))
                    .capture_action(cx.listener(move |this, _: &MoveDown, window, cx| {
                        if this.on_arrow(id, true, window, cx) {
                            cx.stop_propagation();
                        }
                    }))
                    .capture_action(cx.listener(move |this, _: &Paste, window, cx| {
                        if this.paste_image(id, window, cx) {
                            cx.stop_propagation();
                        }
                    }))
                    .capture_action(cx.listener(move |this, _: &IndentInline, window, cx| {
                        // Tab picks the highlighted `/` command, like Enter.
                        if let Some(selected) = this.slash.as_ref().filter(|s| s.block == id).map(|s| s.selected) {
                            this.apply_slash(id, selected, window, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .capture_action(cx.listener(move |this, _: &Escape, _, cx| {
                        if this.slash.as_ref().is_some_and(|s| s.block == id) {
                            this.slash = None;
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }))
                    .child(
                        h_flex()
                            .id(("grip", id))
                            .w(px(20.))
                            .h(px(grip_h))
                            .flex_none()
                            .justify_center()
                            .cursor_grab()
                            .text_color(theme.muted_foreground)
                            .opacity(0.)
                            .group_hover(SharedString::from(format!("block-{id}")), |s| s.opacity(1.))
                            .on_drag(BlockDrag(id), |_, _, _, cx| cx.new(|_| DragGhost))
                            .child(Icon::new(IconName::Grip).size(px(14.))),
                    )
                    .children(marker)
                    .child(body)
                    .children(slash_menu),
            );
        }

        v_flex()
            .w_full()
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| this.drop_images(paths, window, cx)))
            .child(list)
            .child(
            div()
                .id("below-blocks")
                .w_full()
                .min_h(px(160.))
                .cursor_text()
                .on_click(cx.listener(|this, _, window, cx| this.click_below(window, cx))),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{BlockData, BlockKind, commands, detect, parse, shortcut, slash_query, to_markdown};
    use BlockKind::*;

    fn b(kind: BlockKind, text: &str) -> BlockData {
        BlockData { kind, text: text.into() }
    }

    #[test]
    fn parses_every_kind() {
        let md = "# Title\n\nSome text\nsecond line\n\n- a\n- b\n1. one\n2. two\n- [ ] todo\n- [x] done\n\n> q1\n> q2\n\n```rust\nfn x() {}\n```\n\n---";
        assert_eq!(
            parse(md),
            vec![
                b(Heading(1), "Title"),
                b(Paragraph, "Some text\nsecond line"),
                b(Bullet, "a"),
                b(Bullet, "b"),
                b(Numbered, "one"),
                b(Numbered, "two"),
                b(Todo(false), "todo"),
                b(Todo(true), "done"),
                b(Quote, "q1\nq2"),
                b(Code("rust".into()), "fn x() {}"),
                b(Divider, ""),
            ]
        );
    }

    #[test]
    fn round_trips() {
        let blocks = vec![
            b(Heading(2), "Plan"),
            b(Paragraph, "Intro"),
            b(Numbered, "first"),
            b(Numbered, "second"),
            b(Todo(true), "shipped"),
            b(Quote, "a\nb"),
            b(Code(String::new()), "x\n\ny"),
            b(Divider, ""),
            b(Paragraph, "end"),
        ];
        let md = to_markdown(&blocks);
        assert!(md.contains("1. first\n2. second"));
        assert_eq!(parse(&md), blocks);
    }

    #[test]
    fn empty_items_survive_saving() {
        let blocks = vec![b(Todo(false), ""), b(Bullet, ""), b(Todo(true), "")];
        assert_eq!(parse(&to_markdown(&blocks)), blocks);
    }

    #[test]
    fn empty_note_is_one_paragraph() {
        assert_eq!(parse(""), vec![b(Paragraph, "")]);
        assert_eq!(to_markdown(&[b(Paragraph, "")]), "");
    }

    #[test]
    fn markdown_shortcuts() {
        assert_eq!(shortcut(&Paragraph, "# "), Some((Heading(1), "")));
        assert_eq!(shortcut(&Paragraph, "## hi"), Some((Heading(2), "hi")));
        assert_eq!(shortcut(&Paragraph, "- "), Some((Bullet, "")));
        assert_eq!(shortcut(&Paragraph, "12. x"), Some((Numbered, "x")));
        assert_eq!(shortcut(&Paragraph, "[] "), Some((Todo(false), "")));
        assert_eq!(shortcut(&Bullet, "[ ] x"), Some((Todo(false), "x")));
        assert_eq!(shortcut(&Paragraph, "```"), Some((Code(String::new()), "")));
        assert_eq!(shortcut(&Paragraph, "---"), Some((Divider, "")));
        assert_eq!(shortcut(&Paragraph, "a - b"), None);
        assert_eq!(shortcut(&Paragraph, " - x"), None);
        assert_eq!(shortcut(&Heading(1), "# x"), None);
    }

    #[test]
    fn images_round_trip() {
        let md = "before\n\n![](images/a.png)\n\nafter";
        let blocks = parse(md);
        assert_eq!(blocks[1].kind, BlockKind::Image("images/a.png".into()));
        assert_eq!(to_markdown(&blocks), md);
        assert_eq!(parse("![alt](/x/y.png)")[0].kind, BlockKind::Image("/x/y.png".into()));
    }

    #[test]
    fn slash_menu_matching() {
        assert_eq!(slash_query("/"), Some(""));
        assert_eq!(slash_query("/h"), Some("h"));
        assert_eq!(slash_query("/h 1"), None);
        assert_eq!(slash_query("x/"), None);
        assert_eq!(commands("h").len(), 3);
        assert_eq!(commands("list").len(), 2); // "list" key + "Numbered list" label
    }

    #[test]
    fn detects_code_language() {
        assert_eq!(detect("fn main() {\n    let x = 1;\n}"), Some("rust"));
        assert_eq!(detect("const a = (x) => x + 1;"), Some("javascript"));
        assert_eq!(detect("let n: number = 1;\nconst s: string = 'a';"), Some("typescript"));
        assert_eq!(detect("def f(x):\n    return x"), Some("python"));
        assert_eq!(detect("<div class=\"a\">hi</div>"), Some("html"));
        assert_eq!(detect("SELECT id FROM users"), Some("sql"));
        assert_eq!(detect("{\"a\": 1}"), Some("json"));
        assert_eq!(detect("npm install ayn"), Some("bash"));
        assert_eq!(detect("just some words"), None);
    }
}
