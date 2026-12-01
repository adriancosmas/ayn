//! Quick note: a small window opened by the global shortcut.
//! Title plus the same block editor as notes. Ctrl/Cmd+Enter saves it into
//! Notes, Esc closes without saving.

use ayn_core::{Item, Note};
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::input::{Enter, Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme, Theme, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::blocks::NoteBlocks;
use crate::store::Store;
use crate::ui;

pub struct QuickNote {
    /// Glass window on (Settings): blurred, see-through.
    glass: bool,
    store: Store,
    title: Entity<InputState>,
    body: Entity<NoteBlocks>,
    scroll: ScrollHandle,
    error: Option<SharedString>,
    /// Tells the main window a note was added, so its list can refresh.
    saved: async_channel::Sender<()>,
    _title_sub: Subscription,
}

impl QuickNote {
    pub fn new(store: Store, saved: async_channel::Sender<()>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("Untitled"));
        let scroll = ScrollHandle::new();
        let handle = scroll.clone();
        let body = cx.new(|cx| NoteBlocks::new("", handle, window, cx));
        title.update(cx, |s, cx| s.focus(window, cx));
        // No traffic lights: Esc and Cmd+Enter are how this window closes.
        #[cfg(target_os = "macos")]
        window.set_native_titlebar_visibility(false);
        let glass = store.pref("glass").as_deref() == Some("on");
        if glass {
            window.set_background_appearance(WindowBackgroundAppearance::Blurred);
        }
        // Enter in the title moves on to the note.
        let _title_sub = cx.subscribe_in(&title, window, |this: &mut Self, _, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.body.update(cx, |body, cx| body.focus_start(window, cx));
            }
        });
        Self { glass, store, title, body, scroll, error: None, saved, _title_sub }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.title.read(cx).value().trim().to_owned();
        let body = self.body.read(cx).markdown(cx);
        if title.is_empty() && body.trim().is_empty() {
            window.remove_window();
            return;
        }
        match self.store.save(None, Item::Note(Note { title, body, tags: Vec::new() })) {
            Ok(_) => {
                let _ = self.saved.try_send(());
                window.remove_window();
            }
            Err(e) => {
                self.error = Some(format!("Not saved: {e:#}").into());
                cx.notify();
            }
        }
    }
}

/// Open the quick note window, or focus it when it is already open.
pub fn open(
    existing: Option<WindowHandle<QuickNote>>,
    store: Store,
    saved: async_channel::Sender<()>,
    cx: &mut App,
) -> Option<WindowHandle<QuickNote>> {
    // Pressed from another app: bring ayn forward or the window opens behind it.
    cx.activate(true);
    if let Some(handle) = existing
        && handle.update(cx, |_, window, _| window.activate_window()).is_ok()
    {
        return Some(handle);
    }
    let options = WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some("Quick note".into()),
            appears_transparent: cfg!(target_os = "macos"),
            ..Default::default()
        }),
        window_bounds: Some(WindowBounds::centered(None, size(px(620.), px(420.)), cx)),
        focus: true,
        show: true,
        ..Default::default()
    };
    let (handle, _) = match gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| QuickNote::new(store, saved, window, cx))) {
        Ok(opened) => opened,
        Err(e) => {
            eprintln!("quick note: cannot open window: {e:#}");
            return None;
        }
    };
    handle.update(cx, |_, window, _| window.activate_window()).ok();
    handle.downcast::<QuickNote>()
}

impl Render for QuickNote {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut theme = cx.theme().clone();
        if self.glass {
            // Same as the main window: the root's solid colour goes see-through.
            if cx.theme().tokens.background.color.a > 0.6 {
                Theme::update(cx, |t| t.tokens.background = t.tokens.background.color.opacity(0.55).into());
                cx.notify();
            }
            theme.colors.list = theme.colors.list.opacity(0.6);
        }
        let save_keys = if cfg!(target_os = "macos") { "cmd-enter" } else { "ctrl-enter" };
        v_flex()
            .size_full()
            .p_5()
            .gap_3()
            .when(!self.glass, |el| el.bg(theme.colors.list))
            .text_color(theme.foreground)
            .font_family(theme.font_family.clone())
            // Captured before the editor sees the keys: Ctrl/Cmd+Enter saves,
            // Esc closes the window.
            .capture_action(cx.listener(|this, a: &Enter, window, cx| {
                // The inputs bind Cmd/Ctrl+Enter to `Enter { secondary }`, an action
                // that runs before any key handler, so it has to be caught here.
                if a.secondary {
                    cx.stop_propagation();
                    this.save(window, cx);
                }
            }))
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                let k = &ev.keystroke;
                let save = k.key == "enter" && (k.modifiers.control || k.modifiers.platform);
                if save {
                    cx.stop_propagation();
                    this.save(window, cx);
                } else if k.key == "escape" {
                    cx.stop_propagation();
                    window.remove_window();
                }
            }))
            // The strip along the top drags the window.
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(20.))
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move()),
            )
            .child(
                div().font_weight(FontWeight::BOLD).child(Styled::h(
                    Input::new(&self.title).appearance(false).text_size(ui::text_lg()).aria_label("Title"),
                    px(44.),
                )),
            )
            .child(
                div()
                    .id("quick-note-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(self.body.clone()),
            )
            .when_some(self.error.clone(), |el, e| el.child(div().text_color(theme.danger).child(e)))
            .child(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        ui::pill("quick-cancel")
                            .ghost()
                            .label("Cancel")
                            .child(
                                h_flex()
                                    .h(px(20.))
                                    .px_1p5()
                                    .rounded(px(6.))
                                    .bg(theme.muted)
                                    .text_size(ui::text_sm())
                                    .text_color(theme.muted_foreground)
                                    .child("esc"),
                            )
                            .on_click(|_, window, _| window.remove_window()),
                    )
                    .child(
                        ui::pill("quick-save")
                            .primary()
                            .label("Save note")
                            .child(ui::kbd(save_keys))
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
            )
    }
}
