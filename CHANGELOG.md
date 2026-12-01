# Changelog

All notable changes to ayn are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

The version lives once, in the workspace `Cargo.toml` (`[workspace.package]`),
and every crate inherits it (also change the `ayn-core` version in the
desktop and server `Cargo.toml` to match). To release: bump it there, move the
`Unreleased` entries under a new version heading with the date, and tag the
commit `vX.Y.Z`. The desktop app shows the version in Settings.

## [Unreleased]

## [0.4.0] - 2026-12-01

### Added

- The program is now called Ayn (`Ayn.exe`, `Ayn.app`, `./Ayn`) and has an
  app icon. `BUILD.md` explains how to build and package it, and
  `scripts/package_macos.sh` makes the macOS app.
- Tags in the sidebar: pick one to list every note, link, snippet and prompt
  that carries it, laid out as a masonry.
- Last-edit dates on note, link and snippet cards, and "Edited" under the
  title in the item view.
- Images in notes: `/image`, paste (Cmd/Ctrl+V) or drop a picture file. They
  are copied into the data folder (`images/`) and do not sync to the server.
- Settings: choose the data folder, a glass (blurred, see-through) window,
  and your own quick note shortcut.
- Typing `/todo` then Tab turns the block into a to-do.
- HTML snippets get a live preview.
- Snippet "Copy for AI" writes a ready prompt for a coding agent.
- Quick note: Enter in the title moves into the note, and the window has no
  title bar buttons.

### Changed

- Notes and prompts lists are three cards across; note cards are taller.
- Snippet cards and previews are taller and show tags under the title.
- Notes and prompts use the full width; the prompt "When to use it" field is
  gone.
- Back is a filled button. On macOS the title bar is transparent and the
  traffic lights sit on the sidebar.

### Fixed

- Quick note: Cmd/Ctrl+Enter saves; the shortcut opens the window when Ayn is
  in the background.
- Snippet previews appear sooner.

## [0.3.0] - 2026-12-01

### Added

- Quick note (Windows, macOS): press Ctrl+Shift+Space anywhere while ayn is
  running to write a note in a small window; Ctrl/Cmd+Enter saves it to
  Notes, Esc closes. On/off in Settings.
- Open ayn when you sign in (Windows, macOS), in Settings.
- Long code (over 20 lines) in snippets and note code blocks is folded behind
  "Show code"; code shows at full height with no inner scrollbar.
- Note cards show up to three tag chips.
- Release builds for Windows, macOS (Apple Silicon and Intel) and Linux,
  published to GitHub Releases from a version tag
  (`.github/workflows/release.yml`).
- Update check: ayn looks for a newer GitHub release at start (can be turned
  off in Settings), offers the download for your system, and shows "What's
  new" once after you update. Settings shows the version with Check now.
- Live snippet previews (Windows and macOS): React/TSX snippets render in an
  embedded web view on their card and on the detail page, with Tailwind and
  npm packages from esm.sh. `@/components/...` and other `@/` imports resolve
  to your saved snippets by path, `@/lib/utils` falls back to a built-in
  `cn()`, and anything missing shows a labelled placeholder.
  `AYN_NO_PREVIEW=1` turns previews off.
- Snippet detail page: preview with replay, expand and light/dark; file tabs
  with copy; Install section with the shadcn CLI command for bun, npm, pnpm
  and yarn from the snippet's registry item, or the files to copy manually.
- Links store the page's description, fetched with the title and icon;
  links saved earlier fetch it the next time they are opened.
- Snippet cards: per-card light/dark code stage, Copy code and Copy for AI.
- Settings: Theme (System, Light, Dark).

### Changed

- Search: larger clear button with room on the right; it replaces the key
  hint while there is text.
- Every button shows the pointer cursor.
- Prompt card tags wrap instead of being cut off on narrow cards.
- Live previews have rounded corners (the web view is transparent and the
  page draws the rounded stage).
- The sidebar shows no sync line when no sync server is set up.
- Prompt cards: tags sit directly under the title; smaller Copy button.
- Link page: title, tags, URL field and note share one left edge; the
  favicon sits inside the URL field.
- Theme moved from the sidebar into Settings.
- The shortcut list in Settings shows only while shortcuts are on.
- Prompt bodies use the same block editor as notes.
- Link cards: favicon tile, title, page description, tags, Open and
  Copy link.
- Snippet cards follow designbookmark.com: code stage, title and language,
  inset action buttons.
- Prompts grid shows at most 4 columns, so cards are wider and show more of
  the prompt.
- Tags on prompt cards use a smaller chip.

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

[Unreleased]: https://github.com/adriancosmas/ayn/compare/v0.3.0...HEAD
[0.3.0]: https://github.com/adriancosmas/ayn/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/adriancosmas/ayn/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/adriancosmas/ayn/releases/tag/v0.1.0
