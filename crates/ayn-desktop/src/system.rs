//! Operating-system integration on Windows and macOS: starting ayn when the
//! user signs in, and the global quick-note shortcut. Linux gets no-ops (the
//! Settings rows are hidden there).

/// Keys of the quick note shortcut until the user picks others (Settings).
pub const DEFAULT_QUICK_KEYS: &str = "ctrl-shift-space";

type Presses = (async_channel::Sender<()>, async_channel::Receiver<()>);

fn channel() -> &'static Presses {
    static PRESSES: std::sync::OnceLock<Presses> = std::sync::OnceLock::new();
    PRESSES.get_or_init(async_channel::unbounded)
}

/// Presses of the global shortcut. The OS reports them as events, so waiting
/// on this wakes at once, even while ayn is in the background.
pub fn presses() -> async_channel::Receiver<()> {
    channel().1.clone()
}

pub const SUPPORTED: bool = cfg!(any(target_os = "windows", target_os = "macos"));

#[cfg(any(target_os = "windows", target_os = "macos"))]
mod imp {
    use anyhow::{Context, Result};
    use auto_launch::{AutoLaunch, AutoLaunchBuilder, MacOSLaunchMode};
    use global_hotkey::hotkey::{Code, HotKey, Modifiers};
    use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

    fn launcher() -> Result<AutoLaunch> {
        let exe = std::env::current_exe().context("cannot find ayn's executable")?;
        // On macOS start the .app bundle when ayn runs from one, so the Dock
        // and the bundle's settings apply.
        let path = exe
            .ancestors()
            .find(|p| p.extension().is_some_and(|e| e == "app"))
            .unwrap_or(&exe)
            .to_string_lossy()
            .into_owned();
        AutoLaunchBuilder::new()
            .set_app_name("ayn")
            .set_app_path(&path)
            .set_macos_launch_mode(MacOSLaunchMode::LaunchAgent)
            .build()
            .context("cannot set up start at sign-in")
    }

    /// Whether ayn is registered to start at sign-in.
    pub fn start_at_login() -> bool {
        launcher().and_then(|l| Ok(l.is_enabled()?)).unwrap_or(false)
    }

    pub fn set_start_at_login(on: bool) -> Result<()> {
        let l = launcher()?;
        if on { l.enable()? } else { l.disable()? }
        Ok(())
    }

    /// Owns the registration; dropping it releases the shortcut.
    pub struct Hotkey {
        manager: GlobalHotKeyManager,
        hotkey: HotKey,
    }

    impl Hotkey {
        /// Register the shortcut, spelled like `ctrl-shift-space`. Fails when
        /// the keys cannot be used globally or another app already owns them.
        pub fn register(keys: &str) -> Result<Self> {
            let manager = GlobalHotKeyManager::new().context("global shortcuts are unavailable")?;
            let hotkey = parse(keys)?;
            manager
                .register(hotkey)
                .with_context(|| format!("{keys} is already used by another app"))?;
            let id = hotkey.id();
            let tx = super::channel().0.clone();
            GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
                if event.id == id && event.state == HotKeyState::Pressed {
                    let _ = tx.try_send(());
                }
            }));
            Ok(Self { manager, hotkey })
        }

    }

    /// `ctrl-shift-space` (the spelling the key recorder produces) to a hotkey.
    pub(super) fn parse(keys: &str) -> Result<HotKey> {
        let mut rest = keys;
        let mut mods = Modifiers::empty();
        loop {
            let Some((flag, tail)) = [
                ("ctrl-", Modifiers::CONTROL),
                ("alt-", Modifiers::ALT),
                ("shift-", Modifiers::SHIFT),
                ("cmd-", Modifiers::META),
            ]
            .into_iter()
            .find_map(|(p, m)| rest.strip_prefix(p).map(|t| (m, t))) else {
                break;
            };
            mods |= flag;
            rest = tail;
        }
        let code: Code = rest.parse().or_else(|_| named_code(rest)).map_err(|_| anyhow::anyhow!("{keys} cannot be used as a global shortcut"))?;
        Ok(HotKey::new(Some(mods), code))
    }

    /// Key names as the recorder spells them (`a`, `1`, `space`, `f5`) to key codes.
    fn named_code(key: &str) -> Result<Code, ()> {
        let k = key.to_ascii_lowercase();
        let text = match k.as_str() {
            "space" | "enter" | "tab" | "escape" | "backspace" => {
                let mut c = k.chars();
                format!("{}{}", c.next().unwrap().to_ascii_uppercase(), c.as_str())
            }
            s if s.len() == 1 && s.as_bytes()[0].is_ascii_alphabetic() => format!("Key{}", s.to_ascii_uppercase()),
            s if s.len() == 1 && s.as_bytes()[0].is_ascii_digit() => format!("Digit{s}"),
            s if s.starts_with('f') && s[1..].parse::<u8>().is_ok() => s.to_ascii_uppercase(),
            _ => return Err(()),
        };
        text.parse().map_err(|_| ())
    }

    impl Drop for Hotkey {
        fn drop(&mut self) {
            let _ = self.manager.unregister(self.hotkey);
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
mod imp {
    use anyhow::{Result, bail};

    pub fn start_at_login() -> bool {
        false
    }

    pub fn set_start_at_login(_: bool) -> Result<()> {
        bail!("start at sign-in is available on Windows and macOS")
    }

    pub struct Hotkey;

    impl Hotkey {
        pub fn register(_: &str) -> Result<Self> {
            bail!("the quick note shortcut is available on Windows and macOS")
        }
    }
}

pub use imp::{Hotkey, set_start_at_login, start_at_login};

#[cfg(all(test, any(target_os = "windows", target_os = "macos")))]
mod tests {
    use global_hotkey::hotkey::{Code, HotKey, Modifiers};

    #[test]
    fn recorder_spelling_parses() {
        let want = HotKey::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::Space);
        assert_eq!(super::imp::parse("ctrl-shift-space").unwrap(), want);
        assert_eq!(super::imp::parse("cmd-alt-k").unwrap(), HotKey::new(Some(Modifiers::META | Modifiers::ALT), Code::KeyK));
        assert_eq!(super::imp::parse("ctrl-5").unwrap(), HotKey::new(Some(Modifiers::CONTROL), Code::Digit5));
        assert_eq!(super::imp::parse("ctrl-f5").unwrap(), HotKey::new(Some(Modifiers::CONTROL), Code::F5));
        assert!(super::imp::parse("ctrl-???").is_err());
    }
}
