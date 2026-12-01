mod app;
mod editor;
mod favicon;
mod keys;
mod net;
mod blocks;
mod store;
mod ui;
mod preview;
mod quicknote;
mod system;
mod update;

use gpui_kit::component::{Theme, ThemeMode, ThemeRegistry};
use gpui_kit::*;

use crate::app::AppView;
use crate::store::Store;

actions!(
    ayn,
    [
        NewItem,
        FocusSearch,
        ShowNotes,
        ShowLinks,
        ShowSnippets,
        ShowPrompts,
        SyncNow,
        Back,
        ToggleTheme,
        ToggleSidebar
    ]
);

const THEME_JSON: &str = include_str!("../assets/theme.json");

/// Zalando Sans (SIL OFL 1.1, see assets/fonts/OFL.txt), static weights cut
/// by scripts/gen_fonts.py.
const FONTS: [&[u8]; 4] = [
    include_bytes!("../assets/fonts/ZalandoSans-Regular.ttf"),
    include_bytes!("../assets/fonts/ZalandoSans-Medium.ttf"),
    include_bytes!("../assets/fonts/ZalandoSans-SemiBold.ttf"),
    include_bytes!("../assets/fonts/ZalandoSans-Bold.ttf"),
];

/// Serves ayn's own icons (`ayn/*.svg`) and falls back to the component
/// library's bundle for the icons its widgets use internally.
struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<std::borrow::Cow<'static, [u8]>>> {
        if let Some(bytes) = ui::icon_svg(path) {
            return Ok(Some(bytes.into()));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(ui::ICON_FILES.iter().filter(|f| f.starts_with(path)).map(|f| SharedString::from(*f)));
        Ok(paths)
    }
}

fn main() -> anyhow::Result<()> {
    let store = Store::open(store::db_path())?;

    gpui_kit::application().with_assets(AppAssets).run(move |cx| {
        gpui_kit::init(cx);
        // Live snippet previews: one web view host for the app, and a channel
        // for the single message a preview may send ("expand").
        let (preview_tx, preview_rx) = async_channel::unbounded();
        cx.set_global(preview::Previews {
            host: std::rc::Rc::new(std::cell::RefCell::new(preview::Host::new(preview_tx))),
            library: Default::default(),
        });
        if let Err(e) = cx.text_system().add_fonts(FONTS.iter().map(|f| (*f).into()).collect()) {
            eprintln!("fonts: {e:#}; using the system font");
        }
        install_theme(cx);

        keys::bind_all(cx, &keys::load(&store));

        let options = WindowOptions {
            // macOS: no title bar strip; the traffic lights sit on the sidebar.
            titlebar: Some(TitlebarOptions {
                title: Some("Ayn".into()),
                appears_transparent: cfg!(target_os = "macos"),
                traffic_light_position: cfg!(target_os = "macos").then(|| point(px(28.), px(26.))),
            }),
            window_bounds: Some(WindowBounds::centered(None, size(px(1240.), px(780.)), cx)),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| {
            // A saved choice wins; otherwise follow the OS.
            match store.pref("theme").as_deref() {
                Some("light") => Theme::change(ThemeMode::Light, Some(window), cx),
                Some("dark") => Theme::change(ThemeMode::Dark, Some(window), cx),
                _ => Theme::sync_system_appearance(Some(window), cx),
            }
            cx.new(|cx| AppView::new(store, preview_rx, window, cx))
        })
        .expect("open window");
        cx.activate(true);
    });
    Ok(())
}

/// Register the DESIGN.md palette and make it the light/dark pair.
fn install_theme(cx: &mut App) {
    if let Err(e) = ThemeRegistry::global_mut(cx).load_themes_from_str(THEME_JSON) {
        eprintln!("theme: {e:#}; using default theme");
        return;
    }
    let themes = ThemeRegistry::global(cx).themes().clone();
    let (Some(light), Some(dark)) = (themes.get("Ayn Light"), themes.get("Ayn Dark")) else {
        return;
    };
    let (light, dark) = (light.clone(), dark.clone());
    Theme::update(cx, |t| {
        t.light_theme = light;
        t.dark_theme = dark;
    });
}
