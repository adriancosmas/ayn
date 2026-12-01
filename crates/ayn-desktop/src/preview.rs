//! Live previews of React/TSX snippets in an embedded system web view
//! (WebView2 on Windows, WKWebView on macOS). Linux keeps the code stage.
//!
//! The page is self-contained HTML: React and npm packages come from esm.sh,
//! Tailwind v4 from its browser build, and TSX is compiled in the page with
//! Sucrase (see `preview_page.js`). Previews therefore need internet access.
//! Pasted code runs only inside that web view; the page can send the app one
//! message ("expand") and nothing else.

use std::collections::BTreeMap;

use ayn_core::{Snippet, SnippetFile};

/// File key used inside the page: no leading `./` or `src/`, forward slashes.
pub fn file_key(path: &str) -> String {
    let p = path.trim().replace('\\', "/");
    let p = p.trim_start_matches("./");
    p.strip_prefix("src/").unwrap_or(p).to_owned()
}

/// Whether a file looks like React code that a preview can render.
fn is_component_file(f: &SnippetFile) -> bool {
    let lang = f.language.to_ascii_lowercase();
    matches!(lang.as_str(), "tsx" | "jsx" | "typescript" | "javascript" | "ts" | "js")
        || [".tsx", ".jsx"].iter().any(|ext| f.path.ends_with(ext))
}

/// Whether a file is a plain HTML document or fragment.
pub fn is_html_file(f: &SnippetFile) -> bool {
    let path = f.path.to_ascii_lowercase();
    if f.language.eq_ignore_ascii_case("html") || [".html", ".htm"].iter().any(|ext| path.ends_with(ext)) {
        return true;
    }
    // Pasted without a language or file type: markup that opens with a tag or
    // comment is HTML (React files start with import/export).
    let bare = f.language.trim().is_empty() && !path.rsplit('/').next().unwrap_or("").contains('.');
    bare && f.content.trim_start().starts_with('<')
}

/// The file to render: a demo/preview/example/usage file if there is one,
/// else the first component file, else the first HTML file. `None` when
/// nothing is previewable.
pub fn entry_file(sn: &Snippet) -> Option<&SnippetFile> {
    let candidates: Vec<&SnippetFile> = sn.files.iter().filter(|f| is_component_file(f)).collect();
    candidates
        .iter()
        .find(|f| {
            let name = f.path.rsplit('/').next().unwrap_or(&f.path).to_ascii_lowercase();
            ["demo", "preview", "example", "usage"].iter().any(|w| name.contains(w))
        })
        .or_else(|| candidates.first())
        .copied()
        .or_else(|| sn.files.iter().find(|f| is_html_file(f)))
}

/// Plain HTML shown as written. The stage styles go first so the snippet's own
/// CSS wins: a background (the web view is transparent) and the rounded corners.
fn html_page(src: &str, dark: bool, radius: f32) -> String {
    let stage = if dark { "#0a0a0a" } else { "#ffffff" };
    let fg = if dark { "#fafafa" } else { "#0a0a0a" };
    let base = format!(
        "<meta charset=\"utf-8\"><style>html{{background:{stage};color:{fg};clip-path:inset(0 round {radius}px)}}</style>"
    );
    let lower = src.to_ascii_lowercase();
    // After the opening <head> or <html> tag, so a doctype stays first.
    for tag in ["<head", "<html"] {
        if let Some(open) = lower.match_indices(tag).map(|(i, _)| i).find(|&i| {
            lower[i + tag.len()..].starts_with(|c: char| c == '>' || c.is_ascii_whitespace())
        }) && let Some(end) = lower[open..].find('>')
        {
            let at = open + end + 1;
            return format!("{}{base}{}", &src[..at], &src[at..]);
        }
    }
    format!("<!doctype html><html><head>{base}</head><body>{src}</body></html>")
}

pub fn is_previewable(sn: &Snippet) -> bool {
    entry_file(sn).is_some_and(|f| !f.content.trim().is_empty())
}

/// Key for a file with no path: it still needs a unique name in the page.
fn key_for(f: &SnippetFile, sn_ix: usize, file_ix: usize) -> String {
    if f.path.trim().is_empty() {
        let ext = if f.language.is_empty() { "tsx" } else { f.language.as_str() };
        format!("__snippet{sn_ix}_{file_ix}.{ext}")
    } else {
        file_key(&f.path)
    }
}

/// Build the preview page for `sn`. `library` is every saved snippet, used to
/// resolve `@/...` imports by file path; the snippet's own files win.
/// `radius` rounds the stage the page draws: the web view itself is
/// rectangular and transparent, so the card shows through the corners.
pub fn page(sn: &Snippet, library: &[Snippet], dark: bool, detail: bool, radius: f32) -> Option<String> {
    let entry = entry_file(sn)?;
    if !is_component_file(entry) {
        return Some(html_page(&entry.content, dark, radius));
    }
    let mut files: BTreeMap<String, String> = BTreeMap::new();
    // `library` is newest first; insert oldest first so that when two saved
    // snippets share a path, the most recently edited one wins.
    for (i, other) in library.iter().enumerate().rev() {
        for (j, f) in other.files.iter().enumerate() {
            if !f.path.trim().is_empty() {
                files.insert(key_for(f, i + 1, j), f.content.clone());
            }
        }
    }
    let mut entry_key = String::new();
    for (j, f) in sn.files.iter().enumerate() {
        let key = key_for(f, 0, j);
        if std::ptr::eq(f, entry) {
            entry_key = key.clone();
        }
        files.insert(key, f.content.clone());
    }
    let data = serde_json::json!({ "entry": entry_key, "files": files, "detail": detail });
    // `</` inside a <script> would end it early.
    let data = data.to_string().replace("</", "<\\/");
    Some(
        TEMPLATE
            .replace("{{DARK}}", if dark { "dark" } else { "" })
            .replace("{{RADIUS}}", &format!("{radius}"))
            .replace("{{DATA}}", &data)
            .replace("{{LOADER}}", include_str!("preview_page.js")),
    )
}

/// shadcn/ui's neutral theme as Tailwind v4 tokens, so components using
/// `bg-background`, `text-muted-foreground`, `border` and friends render as
/// they do in a shadcn project.
const TEMPLATE: &str = r#"<!doctype html>
<html class="{{DARK}}">
<head>
<meta charset="utf-8">
<script src="https://cdn.jsdelivr.net/npm/@tailwindcss/browser@4.1.13"></script>
<style type="text/tailwindcss">
@custom-variant dark (&:is(.dark *));
@theme inline {
  --color-background: var(--background); --color-foreground: var(--foreground);
  --color-card: var(--card); --color-card-foreground: var(--card-foreground);
  --color-popover: var(--popover); --color-popover-foreground: var(--popover-foreground);
  --color-primary: var(--primary); --color-primary-foreground: var(--primary-foreground);
  --color-secondary: var(--secondary); --color-secondary-foreground: var(--secondary-foreground);
  --color-muted: var(--muted); --color-muted-foreground: var(--muted-foreground);
  --color-accent: var(--accent); --color-accent-foreground: var(--accent-foreground);
  --color-destructive: var(--destructive); --color-border: var(--border);
  --color-input: var(--input); --color-ring: var(--ring);
  --radius-sm: calc(var(--radius) - 4px); --radius-md: calc(var(--radius) - 2px);
  --radius-lg: var(--radius); --radius-xl: calc(var(--radius) + 4px);
}
:root {
  --radius: 0.625rem; --stage: #ffffff;
  --background: oklch(1 0 0); --foreground: oklch(0.145 0 0);
  --card: oklch(1 0 0); --card-foreground: oklch(0.145 0 0);
  --popover: oklch(1 0 0); --popover-foreground: oklch(0.145 0 0);
  --primary: oklch(0.205 0 0); --primary-foreground: oklch(0.985 0 0);
  --secondary: oklch(0.97 0 0); --secondary-foreground: oklch(0.205 0 0);
  --muted: oklch(0.97 0 0); --muted-foreground: oklch(0.556 0 0);
  --accent: oklch(0.97 0 0); --accent-foreground: oklch(0.205 0 0);
  --destructive: oklch(0.577 0.245 27.325);
  --border: oklch(0.922 0 0); --input: oklch(0.922 0 0); --ring: oklch(0.708 0 0);
}
.dark {
  --stage: #0a0a0a;
  --background: oklch(0.145 0 0); --foreground: oklch(0.985 0 0);
  --card: oklch(0.205 0 0); --card-foreground: oklch(0.985 0 0);
  --popover: oklch(0.205 0 0); --popover-foreground: oklch(0.985 0 0);
  --primary: oklch(0.922 0 0); --primary-foreground: oklch(0.205 0 0);
  --secondary: oklch(0.269 0 0); --secondary-foreground: oklch(0.985 0 0);
  --muted: oklch(0.269 0 0); --muted-foreground: oklch(0.708 0 0);
  --accent: oklch(0.269 0 0); --accent-foreground: oklch(0.985 0 0);
  --destructive: oklch(0.704 0.191 22.216);
  --border: oklch(1 0 0 / 10%); --input: oklch(1 0 0 / 15%); --ring: oklch(0.556 0 0);
}
* { border-color: var(--border); }
</style>
<style>
html, body { margin: 0; height: 100%; background: transparent; color: var(--foreground); }
body { overflow: hidden; font-family: ui-sans-serif, system-ui, sans-serif; }
#ayn-stage { position: fixed; inset: 0; border-radius: {{RADIUS}}px; background: var(--stage);
  overflow: hidden; display: flex; align-items: center; justify-content: center; }
#root { max-width: 100%; max-height: 100%; padding: 16px; box-sizing: border-box; }
#ayn-controls { position: fixed; top: 12px; right: 12px; display: flex; gap: 6px; z-index: 2147483647; }
#ayn-controls button { width: 32px; height: 32px; border: 0; border-radius: 999px; cursor: pointer;
  display: grid; place-items: center; background: #7474802e; color: var(--foreground); }
#ayn-controls button:hover { background: #74748047; }
#ayn-controls svg { width: 16px; height: 16px; }
#ayn-status, .ayn-error { position: fixed; left: 12px; bottom: 12px; right: 12px; margin: 0;
  font: 12px ui-monospace, monospace; color: #f87171; white-space: pre-wrap; max-height: 40%; overflow: auto; }
</style>
<script type="importmap">
{ "imports": {
  "react": "https://esm.sh/react@19.1.0",
  "react/jsx-runtime": "https://esm.sh/react@19.1.0/jsx-runtime",
  "react/jsx-dev-runtime": "https://esm.sh/react@19.1.0/jsx-dev-runtime",
  "react-dom": "https://esm.sh/react-dom@19.1.0?external=react",
  "react-dom/client": "https://esm.sh/react-dom@19.1.0/client?external=react"
} }
</script>
</head>
<body>
<div id="ayn-stage"><div id="root"></div></div>
<div id="ayn-controls">
  <button id="ayn-replay" hidden title="Replay"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M3 12a9 9 0 1 0 3-6.7L3 8"/><path d="M3 3v5h5"/></svg></button>
  <button id="ayn-expand" hidden title="Expand"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M15 3h6v6"/><path d="M9 21H3v-6"/><path d="M21 3l-7 7"/><path d="M3 21l7-7"/></svg></button>
  <button id="ayn-theme" title="Light or dark"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4"/></svg></button>
</div>
<pre id="ayn-status" hidden></pre>
<script id="ayn-data" type="application/json">{{DATA}}</script>
<script type="module">
{{LOADER}}
</script>
</body>
</html>
"#;

// ===========================================================================
// Host: native web views laid over the GPUI stage
// ===========================================================================

#[cfg(any(target_os = "windows", target_os = "macos"))]
mod host {
    use std::collections::{HashMap, HashSet};
    use std::hash::{DefaultHasher, Hash, Hasher};
    use std::time::{Duration, Instant};

    use gpui_kit::{Bounds, Pixels, Window};
    use wry::dpi::{LogicalPosition, LogicalSize};
    use wry::{Rect, WebContext, WebView, WebViewBuilder};

    /// Keep at most this many web views alive (hidden ones are reused).
    const MAX_VIEWS: usize = 24;
    /// WebView2 finishes starting up asynchronously and can take keyboard
    /// focus when it does. For this long after creation, every placement
    /// hands focus back to the app so typing elsewhere is not swallowed.
    const SETTLE: Duration = Duration::from_millis(1500);

    struct View {
        webview: WebView,
        html_hash: u64,
        last_used: u64,
        visible: bool,
        created: Instant,
    }

    pub struct Host {
        context: WebContext,
        views: HashMap<String, View>,
        frame: u64,
        messages: async_channel::Sender<(String, String)>,
        /// Views asked for but not created yet: (html, bounds), latest wins.
        pending: HashMap<String, (String, Rect)>,
        last_input: Instant,
    }

    /// Creating a WebView2 runs a nested Windows message loop while it starts,
    /// and keystrokes delivered inside it are lost to the app. So views are
    /// created only after input has been quiet this long, a couple at a time.
    const QUIET: Duration = Duration::from_millis(150);

    impl Host {
        pub fn new(messages: async_channel::Sender<(String, String)>) -> Self {
            let dir = dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("ayn").join("webview");
            Self {
                context: WebContext::new(Some(dir)),
                views: HashMap::new(),
                frame: 0,
                messages,
                pending: HashMap::new(),
                last_input: Instant::now(),
            }
        }

        /// The user pressed a key; postpone creating views.
        pub fn note_input(&mut self) {
            self.last_input = Instant::now();
        }

        /// Create up to `max` queued views if input has been quiet. Returns
        /// true when it created any (the caller should redraw to place them).
        pub fn create_pending(&mut self, window: &Window, max: usize) -> bool {
            if self.pending.is_empty() || self.last_input.elapsed() < QUIET {
                return false;
            }
            let keys: Vec<String> = self.pending.keys().take(max).cloned().collect();
            let mut created = false;
            for key in keys {
                let Some((html, rect)) = self.pending.remove(&key) else { continue };
                self.evict();
                let tx = self.messages.clone();
                let owner = key.clone();
                let built = WebViewBuilder::new_with_web_context(&mut self.context)
                    .with_html(&html)
                    .with_bounds(rect)
                    .with_transparent(true)
                    .with_focused(false)
                    .with_ipc_handler(move |req| {
                        let _ = tx.try_send((owner.clone(), req.body().clone()));
                    })
                    .build_as_child(window);
                if let Ok(webview) = built {
                    let _ = webview.focus_parent();
                    let mut hasher = DefaultHasher::new();
                    html.hash(&mut hasher);
                    self.views.insert(
                        key,
                        View {
                            webview,
                            html_hash: hasher.finish(),
                            last_used: self.frame,
                            visible: true,
                            created: Instant::now(),
                        },
                    );
                    created = true;
                }
            }
            created
        }

        /// Start of an app render: hide every view that is not expected now.
        pub fn begin_frame(&mut self, expected: &HashSet<String>) {
            self.frame += 1;
            self.pending.retain(|key, _| expected.contains(key));
            for (key, view) in self.views.iter_mut() {
                if !expected.contains(key) && view.visible {
                    let _ = view.webview.set_visible(false);
                    view.visible = false;
                }
            }
        }

        pub fn hide(&mut self, key: &str) {
            self.pending.remove(key);
            if let Some(view) = self.views.get_mut(key)
                && view.visible
            {
                let _ = view.webview.set_visible(false);
                view.visible = false;
            }
        }

        /// Show `html` in the view `key`, covering `bounds` (window logical px).
        /// Returns false while the view is still waiting to be created.
        pub fn place(&mut self, key: &str, html: &str, bounds: Bounds<Pixels>, _window: &Window) -> bool {
            let mut hasher = DefaultHasher::new();
            html.hash(&mut hasher);
            let html_hash = hasher.finish();
            let rect = Rect {
                position: LogicalPosition::new(f32::from(bounds.origin.x) as f64, f32::from(bounds.origin.y) as f64).into(),
                size: LogicalSize::new(f32::from(bounds.size.width) as f64, f32::from(bounds.size.height) as f64).into(),
            };
            let frame = self.frame;
            if let Some(view) = self.views.get_mut(key) {
                if view.html_hash != html_hash {
                    let _ = view.webview.load_html(html);
                    view.html_hash = html_hash;
                }
                let _ = view.webview.set_bounds(rect);
                let reveal = !view.visible;
                if reveal {
                    let _ = view.webview.set_visible(true);
                    view.visible = true;
                }
                // Showing or starting a web view can take keyboard focus; give it
                // back so typing (e.g. in search) is not interrupted.
                if reveal || view.created.elapsed() < SETTLE {
                    let _ = view.webview.focus_parent();
                }
                view.last_used = frame;
                return true;
            }
            // New views are created later, when input is quiet (see QUIET).
            self.pending.insert(key.to_owned(), (html.to_owned(), rect));
            false
        }

        /// Drop the least recently used views beyond the limit.
        fn evict(&mut self) {
            while self.views.len() >= MAX_VIEWS {
                let Some(oldest) = self.views.iter().min_by_key(|(_, v)| v.last_used).map(|(k, _)| k.clone()) else {
                    break;
                };
                self.views.remove(&oldest);
            }
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
mod host {
    //! No embedded web view on this platform: callers keep the code stage.
    use std::collections::HashSet;

    use gpui_kit::{Bounds, Pixels, Window};

    pub struct Host;

    impl Host {
        pub fn new(_: async_channel::Sender<(String, String)>) -> Self {
            Self
        }
        pub fn begin_frame(&mut self, _: &HashSet<String>) {}
        pub fn note_input(&mut self) {}
        pub fn create_pending(&mut self, _: &Window, _: usize) -> bool {
            false
        }
        pub fn hide(&mut self, _: &str) {}
        pub fn place(&mut self, _: &str, _: &str, _: Bounds<Pixels>, _: &Window) -> bool {
            false
        }
    }
}

pub use host::Host;

/// Whether live previews run: this platform has an embedded web view and
/// `AYN_NO_PREVIEW` is not set.
pub fn enabled() -> bool {
    platform_supported() && std::env::var_os("AYN_NO_PREVIEW").is_none()
}

/// This platform has an embedded web view (Windows, macOS).
pub fn platform_supported() -> bool {
    cfg!(any(target_os = "windows", target_os = "macos"))
}

// ===========================================================================
// Shared state (a GPUI global): the host and the snippet library
// ===========================================================================

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::{App, Global};

#[derive(Clone)]
pub struct Previews {
    pub host: Rc<RefCell<Host>>,
    /// Every saved snippet, for `@/` resolution. Refreshed by the app.
    pub library: Rc<RefCell<Vec<Snippet>>>,
}

impl Global for Previews {}

impl Previews {
    pub fn get(cx: &App) -> Self {
        cx.global::<Previews>().clone()
    }
}

#[cfg(test)]
mod tests {
    use super::{entry_file, file_key, page};
    use ayn_core::{Snippet, SnippetFile};

    fn file(path: &str, lang: &str, content: &str) -> SnippetFile {
        SnippetFile { path: path.into(), language: lang.into(), content: content.into() }
    }

    #[test]
    fn keys() {
        assert_eq!(file_key("./src/components/ui/button.tsx"), "components/ui/button.tsx");
        assert_eq!(file_key("components\\x.tsx"), "components/x.tsx");
    }

    #[test]
    fn entry_prefers_demo_file() {
        let sn = Snippet {
            files: vec![
                file("components/motion/number-ticker.tsx", "tsx", "export function NumberTicker() {}"),
                file("components/motion/number-ticker-demo.tsx", "tsx", "export function NumberTickerPreview() {}"),
            ],
            ..Default::default()
        };
        assert!(entry_file(&sn).unwrap().path.ends_with("-demo.tsx"));
        let css = Snippet { files: vec![file("a.css", "css", "x")], ..Default::default() };
        assert!(entry_file(&css).is_none());
    }

    #[test]
    fn html_snippet_previews_as_written() {
        let sn = Snippet { files: vec![file("index.html", "html", "<h1>Hi</h1>")], ..Default::default() };
        assert!(crate::preview::is_previewable(&sn));
        let html = page(&sn, &[], false, false, 14.).unwrap();
        assert!(html.contains("<body><h1>Hi</h1></body>") && html.contains("#ffffff"));
        let bare = Snippet { files: vec![file("", "", "<!-- demo -->\n<!doctype html><html><body>x</body></html>")], ..Default::default() };
        assert!(crate::preview::is_previewable(&bare));
        let full = Snippet {
            files: vec![file("", "html", "<!DOCTYPE html><html><head><title>x</title></head><body>b</body></html>")],
            ..Default::default()
        };
        let html = page(&full, &[], true, false, 14.).unwrap();
        assert!(html.starts_with("<!DOCTYPE html><html><head><meta"));
    }

    #[test]
    fn page_includes_library_and_escapes_script_end() {
        let lib = vec![Snippet {
            files: vec![file("components/ui/button.tsx", "tsx", "export const Button = () => null;")],
            ..Default::default()
        }];
        let sn = Snippet {
            files: vec![file("demo.tsx", "tsx", "import { Button } from '@/components/ui/button'; const s = '</script>';")],
            ..Default::default()
        };
        let html = page(&sn, &lib, true, false, 14.).unwrap();
        assert!(html.contains("components/ui/button.tsx"));
        assert!(html.contains(r#""entry":"demo.tsx""#));
        assert!(!html.contains("'</script>'"), "script end must be escaped");
        assert!(html.contains(r#"<html class="dark">"#));
    }
}
