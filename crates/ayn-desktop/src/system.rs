//! Operating-system integration on Windows and macOS: starting ayn when the
//! user signs in, and the global quick-note shortcut. Linux gets no-ops (the
//! Settings rows are hidden there).

/// Global shortcut that opens a quick note, shown in Settings.
pub const QUICK_NOTE_KEYS: &str = "Ctrl+Shift+Space";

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
        /// Register Ctrl+Shift+Space. Fails when another app already owns it.
        pub fn register() -> Result<Self> {
            let manager = GlobalHotKeyManager::new().context("global shortcuts are unavailable")?;
            let hotkey = HotKey::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::Space);
            manager
                .register(hotkey)
                .context("Ctrl+Shift+Space is already used by another app")?;
            Ok(Self { manager, hotkey })
        }

        /// True if the shortcut was pressed since the last call.
        pub fn pressed(&self) -> bool {
            let mut pressed = false;
            while let Ok(event) = GlobalHotKeyEvent::receiver().try_recv() {
                if event.id == self.hotkey.id() && event.state == HotKeyState::Pressed {
                    pressed = true;
                }
            }
            pressed
        }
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
        pub fn register() -> Result<Self> {
            bail!("the quick note shortcut is available on Windows and macOS")
        }

        pub fn pressed(&self) -> bool {
            false
        }
    }
}

pub use imp::{Hotkey, set_start_at_login, start_at_login};
