# ayn

Local-first notes, links, snippets and prompts for developers. Find an item fast, then read or edit it.

## Features

- **Notes**: block editor (text, headings, lists, to-do, quote, code, divider), Markdown shortcuts, `/` block menu, stored as Markdown.
- **Links**: title and favicon fetched automatically.
- **Snippets**: multi-file, syntax highlighted, Copy per file.
- **Prompts**: `{{name}}` / `{{name:default}}` variables become a fill-in form; Copy the filled prompt.
- Tags on every item, search per section, light and dark themes.
- Works offline. Optional sync server.

## Layout

| Crate | Role |
|---|---|
| `crates/ayn-core` | Shared model, hybrid logical clock, last-writer-wins sync merge, prompt templates, link metadata. Compiles to WebAssembly. |
| `crates/ayn-desktop` | Desktop app (GPUI) with a local SQLite store. |
| `crates/ayn-server` | Sync server (axum + SQLite). |

## Run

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
