# Changelog

All notable changes to ayn are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

The version lives once, in the workspace `Cargo.toml` (`[workspace.package]`),
and every crate inherits it. To release: bump it there, move the
`Unreleased` entries under a new version heading with the date, and tag the
commit `vX.Y.Z`. The desktop app shows the version in Settings.

## [Unreleased]

## [0.2.0] - 2026-11-30

### Added

- Notes: drag a block by its six-dot grip to reorder it; code blocks have a
  Copy button.
- Settings: every keyboard shortcut can be changed or reset.
- Deleting an item asks for confirmation first.
- Tags show as small chips with a colour dot unique to each tag, and a
  "+ Add tags" button.
- Code blocks: language menu (searchable, like Notion), automatic language
  detection, Notion-style syntax colours.

### Changed

- Prompt cards in the list show the prompt text (wrapped, up to 8 lines);
  title and tags sit under the card with a Copy button on the right.
- Note headings use the 1.2 type scale (2.986, 2.488, 2.074 rem).
- Delete uses the Reicon Trash6 outline icon; the Back button lines up with
  the page content.

### Fixed

- The caret in the note title matches the title size.

## [0.1.0] - 2026-11-30

First version: a local-first desktop app with an optional sync server.

### Added

- **Shared core (`ayn-core`)**: notes, bookmarks, code snippets and prompts
  as one syncable record type; hybrid logical clock; last-writer-wins merge
  per record; `{{name}}` / `{{name:default}}` prompt templates; page title
  and favicon extraction. Compiles to WebAssembly for the planned web app.
- **Sync server (`ayn-server`)**: axum + SQLite. `POST /api/sync/push`,
  `GET /api/sync/pull`, and `GET /api/linkmeta` behind a bearer token
  (`AYN_TOKEN`). The link fetcher refuses private and reserved addresses and
  re-checks every redirect to block SSRF.
- **Desktop app (`ayn-desktop`, GPUI)**:
  - Local SQLite store; works offline, syncs every 60s when `AYN_SERVER` and
    `AYN_TOKEN` are set, and on demand.
  - Collapsible sidebar, per-section card grid with search, item panel.
  - Notes: Notion-style block editor (text, headings, lists, to-do, quote,
    code, divider) with Markdown shortcuts, a `/` block menu, and Markdown
    storage.
  - Links: title and favicon fetched automatically and cached on disk.
  - Snippets: multi-file, syntax highlighted, Copy per file.
  - Prompts: fill-in form generated from `{{variables}}`, Copy filled prompt.
  - Tags on every item, picked from a combobox or created from its search.
  - Settings: keyboard shortcuts on/off, app version.
  - Light and dark themes (saved per device), Zalando Sans, Reicon icons,
    golden-ratio type scale, motion that honours the OS reduced-motion
    setting.

[Unreleased]: https://github.com/adriancosmas/ayn/compare/v0.2.0...HEAD
[0.2.0]: https://github.com/adriancosmas/ayn/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/adriancosmas/ayn/releases/tag/v0.1.0
