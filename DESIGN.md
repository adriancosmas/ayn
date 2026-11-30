# ayn design

ayn is a personal tool for developers: notes, bookmarks, code snippets, prompts.
The desktop (GPUI) and web (Leptos) clients share this direction.

## Job of the screen

The user does two things: find an item fast, then read or edit it. Everything
on screen serves one of those. No dashboard, no stats, no activity feed.

## Layout

- Floating sidebar card on the left (248px, 16px radius, inset 12px from
  the window, collapsible to a 60px icon column): app name, the four sections
  8px apart, then sync status, Settings and the theme toggle at the bottom.
  The active row (section or Settings) shows its icon in the Filled weight.
- Main area: section name as the page title, set close to the top edge; a
  44px pill search field (no focus ring) with the 44px New button beside it;
  then a grid of item cards.
- Settings opens in the main area like a section: keyboard shortcuts on/off
  (off: shortcuts do nothing and every key hint hides) and the app version.
- Cards are a fixed 196px tall, at least 200px wide; the column count follows
  the window width (4 at 1240px). A card shows the title, one muted detail
  line (host, language, description), and whole lines of preview text, never
  a half-cut line. Prompt cards list their variables at the bottom.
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

- Follows the OS setting until the user picks one with the sidebar toggle
  (Ctrl+Shift+L); the choice is saved per device.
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

- Bookmark row: favicon (16px, sized box reserved so rows never shift),
  title, host in muted text. While metadata is loading, show the URL as the
  title; never a spinner in the row.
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
- Snippet view: file tabs when there is more than one file, highlighted code,
  one Copy button per file. Copy confirms inline ("Copied") for 1.5s.
- Prompt view: body with `{{variables}}` highlighted; a form generated from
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
