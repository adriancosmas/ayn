//! Shared look and motion: type scale, icons, one button shape and height,
//! keyboard hints, and the timings every animation uses.

use std::time::Duration;

use gpui_kit::base::motion::{Interpolate, Transition, transition};
use gpui_kit::component::{IconNamed, Theme, h_flex};
use gpui_kit::component::button::{Button, ButtonRounded};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::*;

// ---- type scale (golden ratio, 1rem = 16px) ----------------------------
// The whole scale is defined; steps not used yet stay available.

#[allow(dead_code)]
pub fn text_xs() -> Rems {
    rems(0.382)
}
pub fn text_sm() -> Rems {
    rems(0.618)
}
pub fn text_base() -> Rems {
    rems(1.)
}
#[allow(dead_code)]
pub fn text_lg() -> Rems {
    rems(1.618)
}
pub fn text_xl() -> Rems {
    rems(2.618)
}
#[allow(dead_code)]
pub fn text_2xl() -> Rems {
    rems(4.236)
}
#[allow(dead_code)]
pub fn text_3xl() -> Rems {
    rems(6.854)
}
#[allow(dead_code)]
pub fn text_4xl() -> Rems {
    rems(11.089)
}
#[allow(dead_code)]
pub fn text_5xl() -> Rems {
    rems(17.942)
}

/// Heading sizes in notes (minor-third scale, 1rem = 16px).
pub fn heading(level: u8) -> Rems {
    match level {
        1 => rems(2.986),
        2 => rems(2.488),
        _ => rems(2.074),
    }
}

// ---- icons ----------------------------------------------------------------

/// Reicon (https://reicon.dev, MIT; see assets/icons/LICENSE), Outline weight.
/// Extracted by scripts/gen_icons.py and served from `ayn/<name>.svg`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IconName {
    NotebookPen,
    Bookmark,
    CodeXml,
    MessageSquareText,
    Trash,
    RefreshCw,
    ExternalLink,
    FilePlus,
    Copy,
    Check,
    X,
    Plus,
    Search,
    ArrowLeft,
    Sun,
    Moon,
    PanelLeftClose,
    PanelLeftOpen,
    Settings,
    #[allow(dead_code)]
    Tag,
    NotebookPenFilled,
    BookmarkFilled,
    CodeXmlFilled,
    MessageSquareTextFilled,
    SettingsFilled,
    Grip,
}

impl IconName {
    fn file(self) -> &'static str {
        match self {
            Self::NotebookPen => "notes",
            Self::Bookmark => "bookmark",
            Self::CodeXml => "code",
            Self::MessageSquareText => "prompt",
            Self::Trash => "trash",
            Self::RefreshCw => "refresh",
            Self::ExternalLink => "external",
            Self::FilePlus => "file-plus",
            Self::Copy => "copy",
            Self::Check => "check",
            Self::X => "close",
            Self::Plus => "plus",
            Self::Search => "search",
            Self::ArrowLeft => "arrow-left",
            Self::Sun => "sun",
            Self::Moon => "moon",
            Self::PanelLeftClose => "sidebar-close",
            Self::PanelLeftOpen => "sidebar-open",
            Self::Settings => "settings",
            Self::Tag => "tag",
            Self::NotebookPenFilled => "notes-filled",
            Self::BookmarkFilled => "bookmark-filled",
            Self::CodeXmlFilled => "code-filled",
            Self::MessageSquareTextFilled => "prompt-filled",
            Self::SettingsFilled => "settings-filled",
            Self::Grip => "grip",
        }
    }

    /// Filled weight, used to mark the active sidebar row. Icons without a
    /// filled version return themselves.
    pub fn filled(self) -> Self {
        match self {
            Self::NotebookPen => Self::NotebookPenFilled,
            Self::Bookmark => Self::BookmarkFilled,
            Self::CodeXml => Self::CodeXmlFilled,
            Self::MessageSquareText => Self::MessageSquareTextFilled,
            Self::Settings => Self::SettingsFilled,
            other => other,
        }
    }
}

impl IconNamed for IconName {
    fn path(self) -> SharedString {
        format!("ayn/{}.svg", self.file()).into()
    }
}

macro_rules! icon_files {
    ($($name:literal),* $(,)?) => {
        /// Embedded SVG bytes for an `ayn/<name>.svg` asset path.
        pub fn icon_svg(path: &str) -> Option<&'static [u8]> {
            let name = path.strip_prefix("ayn/")?.strip_suffix(".svg")?;
            match name {
                $($name => Some(include_bytes!(concat!("../assets/icons/", $name, ".svg"))),)*
                _ => None,
            }
        }
        pub const ICON_FILES: &[&str] = &[$(concat!("ayn/", $name, ".svg")),*];
    };
}

icon_files!(
    "notes", "bookmark", "code", "prompt", "trash", "refresh", "external", "file-plus",
    "copy", "check", "close", "plus", "search", "arrow-left", "sun", "moon",
    "sidebar-close", "sidebar-open", "settings", "tag", "notes-filled", "bookmark-filled",
    "code-filled", "prompt-filled", "settings-filled", "grip",
);

// ---- tags -------------------------------------------------------------------

/// Stable colour per tag name, so a tag keeps its dot everywhere.
pub fn tag_color(name: &str, dark: bool) -> Hsla {
    // FNV-1a over the lowercase name, spread over the hue wheel.
    let hash = name.to_lowercase().bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    hsla((hash % 360) as f32 / 360., 0.7, if dark { 0.62 } else { 0.45 }, 1.)
}

/// Small pill with the tag's own colour dot.
pub fn tag_chip(name: SharedString, theme: &Theme) -> Div {
    let dot = tag_color(&name, theme.mode.is_dark());
    h_flex()
        .h(px(26.))
        .px_2p5()
        .gap_1p5()
        .flex_none()
        .rounded(px(999.))
        .bg(theme.muted)
        .text_size(rems(0.833))
        .child(div().size(px(6.)).rounded_full().bg(dot))
        .child(name)
}

/// Compact tag chip for dense places (prompt cards): one 1.2-scale step
/// smaller than [`tag_chip`] (0.694rem, about 11px).
pub fn tag_chip_small(name: SharedString, theme: &Theme) -> Div {
    let dot = tag_color(&name, theme.mode.is_dark());
    h_flex()
        .h(px(20.))
        .px_2()
        .gap_1()
        .flex_none()
        .rounded(px(999.))
        .bg(theme.muted)
        .text_size(rems(0.694))
        .child(div().size(px(5.)).rounded_full().bg(dot))
        .child(name)
}

/// Full date, "Dec 1, 2026", local time.
pub fn date_full(ms: u64) -> String {
    use chrono::{Local, TimeZone};
    Local.timestamp_millis_opt(ms as i64).single().map(|d| d.format("%b %-d, %Y").to_string()).unwrap_or_default()
}

/// Last-edit date for cards: "Dec 1", with the year when it is not this one.
/// Local time, from the record's clock stamp.
pub fn date(ms: u64) -> String {
    use chrono::{Datelike, Local, TimeZone};
    let Some(when) = Local.timestamp_millis_opt(ms as i64).single() else { return String::new() };
    let fmt = if when.year() == Local::now().year() { "%b %-d" } else { "%b %-d, %Y" };
    when.format(fmt).to_string()
}

// ---- controls ---------------------------------------------------------------

/// Code longer than this many lines is folded until "Show code".
pub const FOLD_LINES: usize = 20;

/// Fade over the bottom of folded code, holding the "Show code" button.
/// `bg` is the panel colour the code sits on.
pub fn fold_fade(bg: Hsla, button: impl IntoElement) -> Div {
    div()
        .absolute()
        .left_0()
        .right_0()
        .bottom_0()
        .h(px(112.))
        .flex()
        .items_end()
        .justify_center()
        .pb_3()
        .bg(linear_gradient(180., linear_color_stop(bg.opacity(0.), 0.), linear_color_stop(bg, 0.75)))
        .child(button)
}

/// Every button in the app is a pill of this height.
pub const BTN_H: f32 = 36.;
/// The search row is the page's main control: the search field and the New
/// button beside it share this taller height.
pub const SEARCH_H: f32 = 44.;

pub fn pill(id: impl Into<ElementId>) -> Button {
    Button::new(id).rounded(ButtonRounded::Size(px(999.))).h(px(BTN_H)).text_size(text_base()).cursor_pointer()
}

/// Square pill for icon-only buttons, so it matches the others' height.
pub fn icon_pill(id: impl Into<ElementId>) -> Button {
    pill(id).w(px(BTN_H))
}

/// Keyboard hint, e.g. `kbd("ctrl-k")`.
pub fn kbd(keys: &str) -> Kbd {
    Kbd::new(Keystroke::parse_with_os(keys, OperatingSystem::Mac).expect("valid keystroke"))
}

// ---- motion -----------------------------------------------------------------

/// Hover and press feedback.
pub const FAST: Duration = Duration::from_millis(140);
/// Panels moving or resizing (sidebar collapse).
pub const MEDIUM: Duration = Duration::from_millis(220);
/// A view appearing (grid, item panel).
pub const ENTER: Duration = Duration::from_millis(200);

pub fn fast() -> Transition {
    Transition::new(FAST)
}

pub fn medium() -> Transition {
    Transition::new(MEDIUM)
}

/// Colour that interpolates in RGB. `Hsla` interpolates its hue, so a fade
/// from grey (hue 0) to indigo (hue ~250) sweeps through green on the way.
#[derive(Clone, Copy, PartialEq)]
struct Rgb(Rgba);

impl Interpolate for Rgb {
    fn interpolate(&self, to: &Self, t: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Rgb(Rgba {
            r: mix(self.0.r, to.0.r),
            g: mix(self.0.g, to.0.g),
            b: mix(self.0.b, to.0.b),
            a: mix(self.0.a, to.0.a),
        })
    }
}

/// Animate a colour toward `target` (see [`Rgb`] for why not `Hsla`).
pub fn color(
    id: impl Into<SharedString>,
    target: Hsla,
    policy: Transition,
    window: &mut Window,
    cx: &mut App,
) -> Hsla {
    transition(id.into(), Rgb(target.to_rgb()), policy, window, cx).0.into()
}

/// Fade and rise a view in once, the first time `id` renders. Skipped when
/// the OS asks for reduced motion.
pub fn enter<E>(el: E, id: impl Into<ElementId>, cx: &App) -> AnyElement
where
    E: IntoElement + Styled + 'static,
{
    if cx.reduce_motion() {
        return el.into_any_element();
    }
    el.with_animation(
        id,
        Animation::new(ENTER).with_easing(ease_out_quint()),
        |el, t| el.opacity(t).top(px(8. * (1. - t))),
    )
    .into_any_element()
}

#[cfg(test)]
mod tests {
    // Not a glob: gpui_kit::* would shadow #[test] with GPUI's test macro.
    use super::{ICON_FILES, IconName, icon_svg};
    use gpui_kit::component::IconNamed;

    #[test]
    fn every_icon_is_embedded() {
        use IconName::*;
        for icon in [
            NotebookPen, Bookmark, CodeXml, MessageSquareText, Trash, RefreshCw, ExternalLink,
            FilePlus, Copy, Check, X, Plus, Search, ArrowLeft, Sun, Moon, PanelLeftClose,
            PanelLeftOpen, Settings, Tag, NotebookPenFilled, BookmarkFilled, CodeXmlFilled,
            MessageSquareTextFilled, SettingsFilled, Grip,
        ] {
            assert!(icon_svg(&icon.path()).is_some(), "{icon:?}");
        }
        assert_eq!(ICON_FILES.len(), 26);
    }
}
