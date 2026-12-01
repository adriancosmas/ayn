# Building Ayn as a program

Ayn is a Rust app. These steps turn the source into something you can
install: `Ayn.app` on macOS, `Ayn.exe` on Windows, `Ayn` on Linux.

## 1. Set up

Install the [Rust toolchain](https://rustup.rs) (stable, edition 2024).

| System | Also needed |
| --- | --- |
| macOS | Xcode command line tools: `xcode-select --install` |
| Windows | Visual Studio Build Tools with the "Desktop development with C++" workload |
| Linux | `sudo apt install libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libvulkan-dev libx11-xcb-dev libxcb1-dev libfontconfig1-dev libfreetype6-dev libasound2-dev` |

Check it works: `cargo test --workspace`.

## 2. Build

### macOS: `Ayn.app`

```sh
scripts/package_macos.sh
```

This builds a release binary and writes `dist/Ayn.app` with the icon, name and
version in place. Drag it to Applications, or run `open dist/Ayn.app`.

It is signed ad hoc, not notarized. On the first launch, right-click the app
and choose **Open**. For a build on another Mac, pass the target:

```sh
rustup target add x86_64-apple-darwin
scripts/package_macos.sh x86_64-apple-darwin     # Intel
scripts/package_macos.sh aarch64-apple-darwin    # Apple Silicon
```

### Windows: `Ayn.exe`

```powershell
cargo build --release -p ayn-desktop
```

The program is `target\release\Ayn.exe`. The icon and name are embedded by
`crates/ayn-desktop/build.rs`, so you can copy that one file anywhere. Windows
SmartScreen warns about unsigned apps: choose **More info, Run anyway**.

### Linux: `Ayn`

```sh
cargo build --release -p ayn-desktop
```

The program is `target/release/Ayn`. To add it to the app menu, copy it to
`~/.local/bin/Ayn`, copy `crates/ayn-desktop/assets/appicon/icon.png` to
`~/.local/share/icons/ayn.png`, and save this as
`~/.local/share/applications/ayn.desktop`:

```ini
[Desktop Entry]
Type=Application
Name=Ayn
Comment=Notes, links, snippets and prompts
Exec=Ayn
Icon=ayn
Terminal=false
Categories=Utility;Development;
```

## 3. Run without packaging

```sh
cargo run -p ayn-desktop
```

This runs the program as `Ayn`, but the Dock shows a plain icon: the icon only
comes from the packaged app (macOS) or the built `.exe` (Windows).

## 4. The icon

The icon is a white "a" on a rounded square in the primary colour `#1F06AC`.
`crates/ayn-desktop/assets/appicon/icon.svg` is the readable source.
To change it, edit the shapes in `scripts/gen_appicon.py` (and the svg), then:

```sh
python3 scripts/gen_appicon.py
```

This rewrites `icon.png` (Linux), `icon.ico` (Windows) and, on a Mac,
`Ayn.icns` (macOS). Commit all three.

## 5. A new version

1. Set `version` in the root `Cargo.toml`, and the `ayn-core` version in
   `crates/ayn-desktop/Cargo.toml` and `crates/ayn-server/Cargo.toml` to match.
2. Run `cargo check` so `Cargo.lock` follows.
3. In `CHANGELOG.md`, move the `Unreleased` notes under the new version.
4. Commit, then `git tag vX.Y.Z && git push origin main vX.Y.Z`.

`.github/workflows/release.yml` then builds Windows, macOS (both chips) and
Linux and publishes the GitHub Release with the changelog section as notes.
The release files are still named `ayn-desktop-<version>-<system>`: the
in-app update check looks for that name.

## Where Ayn keeps your data

`ayn.db` (and `images/`) live in the system data folder under `ayn`, or in the
folder chosen in Settings. Updating or replacing the program never touches them.
