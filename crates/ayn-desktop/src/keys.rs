//! Keyboard shortcuts: defaults, user overrides (saved per device) and the
//! key bindings that follow them.

use std::collections::HashMap;

use gpui_kit::*;

use crate::store::Store;
use crate::{
    Back, FocusSearch, NewItem, ShowLinks, ShowNotes, ShowPrompts, ShowSnippets, SyncNow,
    ToggleSidebar, ToggleTheme,
};

pub struct Shortcut {
    pub id: &'static str,
    pub label: &'static str,
    pub default: &'static str,
    context: Option<&'static str>,
    bind: fn(&'static str, Option<&'static str>) -> KeyBinding,
}

const fn shortcut(
    id: &'static str,
    label: &'static str,
    default: &'static str,
    context: Option<&'static str>,
    bind: fn(&'static str, Option<&'static str>) -> KeyBinding,
) -> Shortcut {
    Shortcut { id, label, default, context, bind }
}

pub const SHORTCUTS: [Shortcut; 10] = [
    shortcut("new", "New item", "ctrl-n", None, |k, c| KeyBinding::new(k, NewItem, c)),
    shortcut("search", "Search", "ctrl-k", None, |k, c| KeyBinding::new(k, FocusSearch, c)),
    shortcut("notes", "Go to Notes", "ctrl-1", None, |k, c| KeyBinding::new(k, ShowNotes, c)),
    shortcut("links", "Go to Links", "ctrl-2", None, |k, c| KeyBinding::new(k, ShowLinks, c)),
    shortcut("snippets", "Go to Snippets", "ctrl-3", None, |k, c| KeyBinding::new(k, ShowSnippets, c)),
    shortcut("prompts", "Go to Prompts", "ctrl-4", None, |k, c| KeyBinding::new(k, ShowPrompts, c)),
    shortcut("back", "Back to the list", "escape", Some("AynApp"), |k, c| KeyBinding::new(k, Back, c)),
    shortcut("sidebar", "Collapse or expand sidebar", "ctrl-b", None, |k, c| KeyBinding::new(k, ToggleSidebar, c)),
    shortcut("theme", "Switch light and dark", "ctrl-shift-l", None, |k, c| KeyBinding::new(k, ToggleTheme, c)),
    shortcut("sync", "Sync now", "ctrl-shift-s", None, |k, c| KeyBinding::new(k, SyncNow, c)),
];

pub fn find(id: &str) -> Option<&'static Shortcut> {
    SHORTCUTS.iter().find(|s| s.id == id)
}

/// Keys of every shortcut: the saved override, else the default.
pub fn load(store: &Store) -> HashMap<&'static str, String> {
    SHORTCUTS
        .iter()
        .map(|s| (s.id, store.pref(&format!("key.{}", s.id)).unwrap_or_else(|| s.default.to_owned())))
        .collect()
}

/// Register the defaults, then move any shortcut the user changed.
pub fn bind_all(cx: &mut App, keys: &HashMap<&'static str, String>) {
    cx.bind_keys(SHORTCUTS.iter().map(|s| (s.bind)(s.default, s.context)));
    for s in &SHORTCUTS {
        if keys[s.id] != s.default {
            rebind(cx, s, s.default, &keys[s.id]);
        }
    }
}

/// `KeyBinding::new` wants `'static` text. A leaked string per rebind is a few
/// bytes, and only happens when the user picks new keys.
fn leak(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
}

/// Later bindings win, so the old keys are bound to nothing and the new keys
/// to the action.
pub fn rebind(cx: &mut App, s: &Shortcut, old: &str, new: &str) {
    if old == new {
        return;
    }
    cx.bind_keys([KeyBinding::new(leak(old), NoAction, s.context), (s.bind)(leak(new), s.context)]);
}

/// Keystroke text (`ctrl-shift-k`) for a key press, as the key bindings spell it.
pub fn spell(ev: &KeyDownEvent) -> String {
    let m = ev.keystroke.modifiers;
    let mut out = String::new();
    for (on, name) in [(m.control, "ctrl"), (m.alt, "alt"), (m.shift, "shift"), (m.platform, "cmd"), (m.function, "fn")] {
        if on {
            out.push_str(name);
            out.push('-');
        }
    }
    out.push_str(&ev.keystroke.key);
    out
}
