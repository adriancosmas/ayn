# ayn design

ayn is a personal tool for developers: notes, bookmarks, code snippets, prompts.
The desktop (GPUI) and web (Leptos) clients share this direction.

## Job of the screen

The user does two things: find an item fast, then read or edit it. Everything
on screen serves one of those. No dashboard, no stats, no activity feed.

## Layout

- Floating sidebar card on the left (248px, 16px radius, inset 12px from
  the window, collapsible to a 60px icon column): app name, the four sections
  8px apart, then (only when a sync server is set up) sync status, an
  "Update to vX" row when a release is available, and Settings at the bottom.
  The active row (section or Settings) shows its icon in the Filled weight.
- Main area: section name as the page title, set close to the top edge; a
  44px pill search field (no focus ring) with the 44px New button beside it;
  then a grid of item cards.
- Settings opens in the main area like a section: Theme (System / Light /
  Dark), keyboard shortcuts on/off, the shortcut list (shown only while
  shortcuts are on; off also hides every key hint), on Windows and macOS
  "Open ayn when you sign in" and the quick note shortcut, and the version.
- Quick note window (Ctrl+Shift+Space): title and the note block editor;
  Cancel (Esc) and Save note (Ctrl/Cmd+Enter) bottom right.
- Code over 20 lines (snippet detail, note code blocks) shows 20 lines under a
  fade with "Show code (N lines)"; once open, "Hide code" sits below it.
- Every clickable element uses the pointer cursor.
- Cards are a fixed 196px tall, at least 200px wide; the column count follows
  the window width (4 at 1240px). A card shows the title, one muted detail
  line (host, language, description), and whole lines of preview text, never
  a half-cut line. Prompt cards list their variables at the bottom.
- The Prompts grid caps at 4 columns so each card is wide enough for longer
  prompt text; its tags use the compact chip (20px, 0.694rem).
- Grid and item panel stop widening at 1440px and stay centred, so a
  full-screen window adds margin instead of stretching rows and search.
- Clicking a card opens the item full-width in the main area, inside a
  rounded card, with a Back button. Esc or clicking the section again returns
  to the grid.
- Shortcuts are shown with the Kbd component, never as plain text: in the
  section rows, the search field, the New button, Back, and the sidebar
  actions.
- `Ctrl/Cmd+K` focuses search. A palette across all sections is planned.

## Theme

- Settings > Theme: System follows the OS; Light or Dark overrides it. The
  choice is saved per device. Ctrl+Shift+L still flips light/dark.
- Two surface levels: the page background, and surfaces (sidebar, cards,
  item panel, search field) one step lighter in dark and white in light.
  Surfaces separate by colour, never by borders.
- Dark mode uses neutral greys only (no hue).
- Primary `#1F06AC`. It marks: the one primary action per view (New, Copy,
  Open), the selected section, keyboard focus. Nothing else.

| Token         | Light     | Dark      |
|---------------|-----------|-----------|
| background    | `#F5F5F5` | `#0A0A0A` |
| surface       | `#FFFFFF` | `#171717` |
| surface hover | `#FAFAFA` | `#1F1F1F` |
| muted         | `#EBEBEB` | `#262626` |
| text          | `#171717` | `#FAFAFA` |
| text-muted    | `#525252` | `#A3A3A3` |
| primary fill  | `#1F06AC` | `#5B45F5` |
| primary text, focus ring | `#1F06AC` | `#9D8FFF` |

`#1F06AC` nearly disappears on the dark background (1.6:1), so dark mode
lifts the primary fill to `#5B45F5` (white text 5.8:1; fill against the page
3.4:1) and uses the `#9D8FFF` tint for anything read as text (links, focus
ring, selection; 6.7:1 on surface). Light mode keeps `#1F06AC` (white text
12.5:1).
Generate with `scripts/gen_theme.py`.

## Type

- Zalando Sans for all UI and preview text (SIL OFL 1.1). Static Regular,
  Medium, SemiBold and Bold are cut from the Google Fonts variable font by
  `scripts/gen_fonts.py` and embedded in the binary.
- Golden-ratio scale, 1rem = 16px (`ui::text_*`):

| Token | rem    | px    | Used for                                      |
|-------|--------|-------|-----------------------------------------------|
| xs    | 0.382  | 6.1   | not used                                      |
| sm    | 0.618  | 9.9   | secondary lines: card detail line, sync status, prompt variable chips |
| base  | 1      | 16    | body, sidebar, buttons, card text, messages   |
| lg    | 1.618  | 25.9  | Heading 1 inside a note                       |
| xl    | 2.618  | 41.9  | page title, item title in the panel           |
| 2xl–5xl | 4.236–17.942 | 67.8–287 | not used                         |

  sm (9.9px) is small for reading; keep it to short secondary labels and
  never use it for anything the user must read to act (errors use base).
- Code and snippets: platform monospace (Consolas on Windows).

## Shape and depth

- No borders anywhere. The focus ring on inputs stays: it is the keyboard
  focus indicator, not decoration.
- Every button is a pill, 36px tall; icon-only buttons are 36px circles.
  The one exception is the search row: field and New button are 44px.
  Sidebar actions (sync, Settings, theme) are full-width rows like the
  section rows.
- Controls whose library default relies on a border (the to-do checkbox) are
  drawn as filled shapes instead: muted square, primary when checked.
- Radius: 8px inputs, 12px cards, 16px sidebar and item panel.
- No shadows except floating layers (menus, tooltips).

## Components

- Link card (min 300px wide, 220px tall): 40px rounded tile holding the
  favicon (or the title's first letter until it loads), title; the page's
  own description (`og:description` / `meta description`, fetched with the
  title) in three lines; small tag chips bottom-left; Open and Copy link
  icon buttons bottom-right. Falls back to the user's note, then the host.
- Note view (Notion-style): the note is a list of blocks edited in place and
  styled as they read; there is no preview mode. Blocks: text, Heading 1–3,
  bulleted, numbered, to-do, quote, code, divider.
  - Typing a Markdown marker at the start of a text block converts it
    (`# `, `## `, `### `, `- `, `1. `, `[] `, `> `, ``` ``` ```, `---`).
  - `/` in an empty block opens the block menu; Up/Down pick, Enter applies,
    Esc closes.
  - Enter starts the next block (lists continue; Enter on an empty item
    leaves the list). Shift+Enter breaks the line. Backspace at the start
    turns a block back into text, then joins it to the one above. Up/Down
    at the first/last line move between blocks.
  - The view scrolls to keep the block being typed in visible.
  - Stored as Markdown (`blocks.rs` parses and writes it), so notes stay
    portable and sync unchanged.
- Tags (every item): a multi-select combobox under the title listing every
  tag in use; "Create tag from search" adds the typed text as a new tag.
- Icons: Reicon Outline (MIT, `assets/icons/LICENSE`), extracted by
  `scripts/gen_icons.py`. The component library's own internals (input
  clear button, editor fold arrows) still use its bundled Lucide set.
- Snippet card, after designbookmark.com (tokens read from its CSS): 8px
  padded panel, 20px radius; a 240px code stage (14px radius) with a 32px
  round chip top-right that flips that card's stage between dark `#0A0A0A`
  and light `#FFFFFF`; title (medium) and `language · path` (13px muted)
  with an Open icon; two inset action buttons (36px, 8px radius, 13px
  medium muted text that brightens on hover): Copy code and Copy for AI
  (a prompt naming each file's path with its code). Min width 300px.
- Live preview (Windows, macOS): a native web view laid over the stage. It
  draws above everything GPUI draws, so it is hidden whenever its stage is
  partly scrolled out, filtered out by search, or could be covered (tag menu,
  delete dialog). The stage shows the code underneath while a preview loads.
  The light/dark chip, replay and expand live inside the preview page.
- Snippet detail: description; preview stage (380px, expandable to the
  panel); code panel with file tabs (pill segment), add/remove file, copy,
  path and language fields and the editor; Install: CLI / Manual segment,
  package manager tabs (bun, npm, pnpm, yarn) over the `shadcn add` command
  with copy and the registry item field, or a "Create `path`" row per file
  with Copy source.
- Prompt card tile: title and tag chips stacked tightly under the card, a
  compact 28px Copy beside them.
- Prompt view: the body uses the note block editor (same blocks, shortcuts
  and `/` menu; stored as Markdown); a form generated from
  the variables; Copy renders the filled prompt. Missing required values are
  named in the error, not just outlined in red.

## States

- Empty collection: say what it holds and give the one action
  ("No snippets yet. Press Ctrl+N to save code you reuse.").
- Offline / sync error: one quiet line at the bottom of the sidebar with the
  cause and a Retry action. Local edits keep working.

## Motion

Motion explains a change of place or state; nothing loops. All of it is
skipped when the OS asks for reduced motion.

| What                              | Motion                                   | Time    |
|-----------------------------------|------------------------------------------|---------|
| Sidebar collapse / expand (Ctrl+B)| width eases between 248px and 60px; labels drop out below 180px so text never squeezes | 220ms |
| Section grid / item panel appears | fades in and rises 8px                   | 200ms   |
| Card hover                        | lifts 3px, surface lightens              | 140ms   |
| Sidebar row hover / select        | background fades in                      | 140ms   |
| Press (cards, nav)                | opacity 85% while held                   | instant |
| Copy                              | icon and label switch to Check / "Copied" for 1.5s | - |

Colour fades interpolate in RGB (`ui::color`): interpolating `Hsla` sweeps
the hue, so grey to indigo flashed green on the way. Timings live in
`crates/ayn-desktop/src/ui.rs`.
