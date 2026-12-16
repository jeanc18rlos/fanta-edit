---
name: fanta-design
description: >-
  Design real UI on the Fanta canvas with the native design tools — build
  screens, cards, and layouts in the open .fig/Fanta project. Use when the
  user wants to lay out a UI, design a screen or component, restyle nodes, or
  match a reference mockup on the canvas. Covers the state → edit → screenshot
  loop, canvas op mechanics, FNX source editing for advanced styling, depth &
  material, and typography.
---

# Designing on the Fanta canvas

The design canvas renders the open `.fig` file or Fanta project. Three native
tools drive it — no MCP setup required:

- **`design_state`** — read the document: pages, selection, viewport, node
  trees (`page`), or full node detail (`nodes`). Ids and geometry come from
  here; never guess them.
- **`design_edit`** — apply a batch of ops as ONE undoable transaction. If any
  op fails the whole batch rolls back and the result names the failing op —
  fix it and resend.
- **`design_screenshot`** — render a PNG of a page or a node's region into the
  thread. This is your eyes; use it.

The user must have a `.fig` file or Fanta project open; the tools target the
most recently focused canvas. If they error with "no design canvas", ask the
user to open one.

## The loop

1. **Inspect** — `design_state` (no args) for the overview, then
   `design_state {page: N}` for the node tree of the page you'll work on.
2. **Build visibly** — `design_edit` with a small ops batch for one component
   or coherent section. Give each batch a `label` (one undo step). Edits paint
   progressively, with a cursor at each affected element. Show each component
   on the current page or open and focus its own page/file tab, then place a
   representative instance before creating the next component.
3. **Verify** — `design_screenshot {node: <frame-id>}` after each substantive
   batch and READ the image. Coordinates lie; pixels don't.
4. **Refine** — target nodes by id from the returned `created` list or a
   fresh `design_state`.

Use `report_agent_activity` at every visible milestone with the actual
`page`, `node` or `world`, plus `source_path` and `workspace` (`canvas`,
`variables`, `code`) when switching files or editor tabs. Choose a mage name
such as Merlyn, Morgana, Cornelius or Severus and keep it stable. Users who
follow you should see the file and place where you are working. Delegated
agents must follow these visibility rules and receive the reference images.

## Canvas ops (`design_edit`)

- `create_node` — `node_type`: `frame` (clipping container with background),
  `rectangle`, `ellipse`, `text`. `x`/`y` are world coordinates of the
  top-left corner; `width`/`height` required; `fill` is `#RRGGBB` or
  `#RRGGBBAA` (for text it's the glyph color); text nodes take `text` and
  `font_size`. Pass `parent` (a frame/group id) to nest — omit it and the
  node lands on the active page root.
- `create_image` — place an image as a bitmap layer. `source` is base64 (or
  a `data:image/...;base64,` URI) of the encoded bytes; it is ingested as a
  project asset and persists to `assets/images/` on save. Omit
  `width`/`height` for the natural pixel size (give one and the other keeps
  the aspect ratio). For an image that lives at a URL — especially a
  finished AI generation — use the `place_generation` tool instead, which
  downloads and places in one step and records provenance.
- `set_props` — change only the provided fields: `name`, `x`, `y`, `width`,
  `height`, `opacity`, `fill`, `corner_radius` (rectangles/frames), `text`
  (text nodes), `hidden`, `locked`.
- `reparent` — move a node under a new parent, preserving its world position.
  `index` 0 is the bottom of the stack; omit to place on top.
- `delete` — removes the whole subtree. `select` — sets the editor selection
  (useful to show the user what you changed). `set_viewport` — persisted
  document viewport.

Mechanics that matter:

- **Nest as you create.** Create the outer frame first, then pass its id as
  `parent` for children (its id is in the same batch's result only AFTER the
  batch runs — so create structure in one batch, read `created`, then fill it
  in the next batch, or compute absolute coordinates and `reparent`).
- **Z-order is creation order** within a parent: later nodes render on top.
  Backgrounds first, content after.
- **Coordinates are world-space** even for nested children — the tools rebase
  them under the parent for you.
- **Size text boxes for their content.** A text node keeps its created box;
  text wraps to the box width. Default type is Inter 16px black.

## When ops aren't enough: edit the FNX source

The `design_edit` schema lists every native op, including auto layout,
components, styling and variable bindings, and `design_system` reports the
project's components, variables and modes. Prefer native edits for visible
progress. When an operation is unavailable, edit the project's `.fnx` or
typed JSON sources with the normal `read_file`/`edit_file` tools. Save and
show one complete component or section before moving to the next:

- Sources live in the project directory: `pages/<page-slug>/page.fnx` and
  `components/<component-slug>/master.fnx` (a variant's is
  `components/<set-slug>/<variant-slug>/master.fnx`); folders are slugs of the
  design's name, and `design_state` reports each page's `source` path and the
  `project_root`. FNX is JSX-like: element = node, attributes = the node's
  serde fields. The web files (SVG, CSS, HTML) are an export written outside
  the project, never source.
- To add a node, write a new element without an `id` where it belongs; the
  load gives it an id and the next save writes it. Keep every existing
  element's `id`.
- The canvas reloads from DISK, not from a dirty buffer: SAVE the FNX buffer
  (or write with `edit_file`, which saves) to trigger the reload (~300ms
  debounce); then `design_screenshot` to verify.
- JSON files are editable. Inspect their current schema, preserve
  identities and validate the complete project before saving; JSON syntax
  alone is insufficient. Invalid saves retain the last valid canvas. Never
  edit the `.ids.json` id sidecars: the editor keeps them in sync, and a
  missing or damaged one is rebuilt from the ids in the source.
- Do NOT mix lanes mid-flight: while an FNX buffer has unsaved edits the
  canvas is locked (`design_edit` will refuse with `source_edit_locked`).
- A freshly opened `.fig` has no source tree until the user saves it as a
  Fanta project; canvas ops still work in memory.

### FNX pitfalls (each of these has burned an agent before)

- **Layout and style are plain attributes, not JSON structs**:
  `<Frame layout="column" gap={16} padding={24} background="$Theme/surface">`,
  `<Text content="Team" font_size={24} font_weight={600} color="#111827" />`,
  `fill="#2563EB"`, `border="1 $Theme/line"`, `width="fill"`. `AGENTS.md` in the
  project lists them all.
- **Shared styles go in `page.fss`** beside `page.fnx` (`master.fss` for a
  component), imported with `import "./page.fss";`. A rule styles every layer
  of its name: `.member-row { layout: row; gap: 12; }` is for layers named
  "Member row". An attribute on a layer wins over its rule.
- **Inside a JSON payload a color is a `fnxColor("#RRGGBB[AA]")` call**, never
  bare hex.
- **Gradient fills are NESTED.** A fill of kind `gradient` wraps a `gradient`
  object that has its own `kind`:
  `{"kind": "gradient", "gradient": {"kind": "linear", "start": [0,0],
  "end": [0,1], "stops": [...]}}` — not `{"kind": "linear", ...}` at the
  fill level. Gradient kinds: `linear`, `radial`, `angular`, `diamond`;
  coordinates are node-local 0–1 space.
- **Shadow kinds are `drop` and `inner`** — NOT `drop_shadow` /
  `inner_shadow`. A shadow effect needs `color`, `blur`, `spread`,
  `offset: [dx, dy]`.
- **Link a file by its project path**:
  `<Image asset="images/photo.png" x={0} y={0} width={64} height={48} />`.
  `natural_size` is read from the file when you leave it out. The path must
  stay inside the project (no absolute paths, `..` or URLs). There is no
  `fills` field on an image node — tinting is the separate `tint` attribute.
- **Asset id spelling is asymmetric.** An `asset` that names a stored asset
  is the BARE 26-char ULID (e.g. `01JC…`), but the file on disk and
  human-facing names use the `a_<ULID>` display form
  (`assets/images/a_01JC….png`). Strip or add the `a_` prefix accordingly;
  never write `a_…` into an `asset` attribute.
- **Fonts are files in `fonts/`.** Put a `.ttf`, `.otf`, `.ttc` or `.otc` file
  there and name its family in a text style; it loads when the project opens.

## Depth & material — don't ship flat

Solid gray rectangles read as "placeholder". Even in phase-1 ops you have
opacity, layered fills, and rounded corners; the FNX lane opens shadows,
gradients, and blurs:

- Lift cards and floating panels with a soft drop shadow (FNX `effects`):
  low-alpha black (`#00000026`), cards ~`dy 6, blur 18`, popovers
  `dy 14, blur 40`.
- Two close gradient stops beat one solid on heroes and primary buttons.
- Layer translucent white/black rectangles over a base fill for cheap
  elevation when staying in canvas ops.
- One consistent corner-radius scale (e.g. 8 for cards, 6 for buttons).

## Typography

The house font is **Inter** (bundled, the default — don't set a family for
UI). Hierarchy comes from size + weight, not from more fonts: titles
600/16–20, body 400/14, captions 400/12 muted. Weight and family changes are
FNX-lane edits for now; `font_size` and color are available at creation.

## Scale to the ask

A quick layout → one or two `design_edit` batches + one screenshot. A full
screen → structure batch (frames), content batches (text/shapes per section),
a screenshot per section, and FNX passes for auto-layout and depth. Keep
frames ≤ 1920×1080 and screenshot a FRAME or node, not a sprawling page.
