# Ayn

Local-first notes, links, snippets and prompts for developers. Find an item fast, then read or edit it.

## Features

- **Notes**: block editor (text, headings, lists, to-do, quote, code, divider), Markdown shortcuts, `/` block menu, stored as Markdown.
- **Links**: title, favicon and page description fetched automatically.
- **Snippets**: multi-file, syntax highlighted, Copy per file. React/TSX snippets render as a live preview (Windows and macOS), including `@/components/...` imports from your other saved snippets; install commands for the shadcn CLI.
- **Prompts**: `{{name}}` / `{{name:default}}` variables become a fill-in form; Copy the filled prompt.
- Tags on every item, search per section, light and dark themes.
- Works offline. Optional sync server.

## Install

Download the build for your system from [Releases](https://github.com/adriancosmas/ayn/releases):

| System | File | First run |
|---|---|---|
| Windows (x64) | `ayn-desktop-<version>-windows-x86_64.zip` | Unzip, run `Ayn.exe`. SmartScreen: *More info → Run anyway* (the build is not signed). |
| macOS (Apple Silicon / Intel) | `ayn-desktop-<version>-macos-aarch64.zip` / `-x86_64.zip` | Unzip, move `Ayn.app` to Applications, right-click → *Open* the first time (not notarized). |
| Linux (x64) | `ayn-desktop-<version>-linux-x86_64.tar.gz` | Extract, run `./Ayn`. |

ayn checks Releases when it starts (Settings → turn off) and offers the download when a newer version exists. Your data stays where it is between versions.

### Live previews

Snippet previews run in the system web view (WebView2 on Windows, WKWebView on macOS; Linux shows the code instead). React, Tailwind and npm packages load from esm.sh and jsDelivr, so previews need internet. Set `AYN_NO_PREVIEW=1` to turn them off.

## Layout

| Crate | Role |
|---|---|
| `crates/ayn-core` | Shared model, hybrid logical clock, last-writer-wins sync merge, prompt templates, link metadata. Compiles to WebAssembly. |
| `crates/ayn-desktop` | Desktop app (GPUI) with a local SQLite store. |
| `crates/ayn-server` | Sync server (axum + SQLite). |

## Run

To build a program you can install (Ayn.app, Ayn.exe), see [BUILD.md](BUILD.md).

Requires a recent stable Rust toolchain (edition 2024).

```sh
cargo run -p ayn-desktop
```

### Sync server (optional)

```sh
AYN_TOKEN=secret cargo run -p ayn-server
```

| Variable | Default | Meaning |
|---|---|---|
| `AYN_TOKEN` | required | Bearer token |
| `AYN_ADDR` | `127.0.0.1:7878` | Listen address |
| `AYN_DB` | `ayn.db` | SQLite file |

Point the desktop app at it:

```sh
AYN_SERVER=http://127.0.0.1:7878 AYN_TOKEN=secret cargo run -p ayn-desktop
```

The app syncs every 60 seconds and on demand.

## Keyboard

| Key | Action |
|---|---|
| `Ctrl/Cmd+K` | Focus search |
| `Ctrl+Shift+L` | Toggle theme |
| `Esc` | Back to the grid |

Shortcuts can be changed, reset or turned off in Settings.

## Test

```sh
cargo test --workspace
```

## More

- [DESIGN.md](DESIGN.md): UI direction
- [CHANGELOG.md](CHANGELOG.md): releases and versioning

## Releasing

1. Bump `version` in the root `Cargo.toml` and move the `Unreleased` notes in `CHANGELOG.md` under the new version.
2. Commit, then tag and push: `git tag vX.Y.Z && git push origin main vX.Y.Z`.
3. `.github/workflows/release.yml` builds Windows, macOS (Apple Silicon and Intel) and Linux, and publishes the GitHub Release with the changelog section as notes.
