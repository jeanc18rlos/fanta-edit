# Working on this Fanta design project

This directory is a Fanta *design project*: a Figma-class design stored as
editable web-standard source files — SVG, CSS, HTML, JS and JSON. **The design
is the source of truth.** Editing these files edits the design. When this
project is open in the editor, saving your edits to these files updates the
canvas about 300 ms later, and edits made on the canvas save back to these
same files. So working here as a text agent *is* the design-to-canvas loop —
no export step. Opening `index.html` in any browser views the project without
Fanta at all.

If Fanta is running with this project open you also have a more direct route: a
live MCP server that reads and edits the focused canvas. Prefer reading and
editing the actual project source files for building and changing designs.
Use the live canvas tools to inspect progress, check screenshots, and perform
operations that require editor state. Try available tools before claiming
missing access. Read *Driving the open canvas over MCP* below and call
`get_guidelines` before designing.

## Safe source edits

Read `fanta.md` for this project’s product, visual direction, layout and acceptance
criteria. Preserve customized specifications. Inspect the live `get_design_system`
tool for existing components, variable collections, modes, values and bindings.
Build semantic foundation variables before components; compose repeated UI from
instances. Variables live in `doc/variables.json`, document mode pins in
`doc/active_modes.json`; preserve their existing ids and value schema.

Use explicit auto-layout sizing/alignment: button labels can hug unwrapped text
inside padded, min-constrained aligned frames; card paragraphs should auto-height
at their assigned width. Do not compensate for container errors with manual
child-coordinate nudges. Verify wrapping and alignment at representative sizes.

The SVG and CSS are generated, canonical source: edit values inside the emitted
dialect (see *Editing the web sources* below) rather than reformatting whole
files, and save only complete, well-formed documents. Structure lives in each
design's SVG, styling in the stylesheet beside it (`page.css` /
`master.css`), and the complete node records in the
neighboring `nodes.json`; anything a load cannot keep is reported per node in
`report.json` on the next save — nothing is silently dropped. Build large
designs through small, complete frame or component edits; do not stream a
whole large page in one tool response. A project that still holds `.fnx`
sources is a legacy project: it opens normally and converts to the web layout
on its first save. For a legacy `.fnx` edit, external file agents can call
`validate_fnx_source` with a complete candidate before writing it.

## Directory layout

```
fanta.json                       # project manifest (format tag, versions, "storage": "web") — do not hand-edit
index.html, viewer.js            # dependency-free viewer: open index.html in a browser — generated
canvas.js, editor.js             # the browser canvas component and its edit mode; editing
                                 #   activates under `script/serve-project` — generated
design.css                       # imports each design's stylesheet; add project-wide rules here
tokens.css                       # variable collections/modes as CSS custom properties — generated
                                 #   from doc/variables.json; not a hand-edit surface
pages.js                         # the viewer's page manifest — generated
report.json                      # last save's warnings and anything a load could not keep — generated
doc/
  metadata.json                  # title + timestamps
  variables.json                 # design variables / tokens and their modes
  active_modes.json              # which mode is active per variable collection
  motion.json                    # animation clips, tracks, and keyframes
  flow_start.json                # prototype start page (or null)
  flows.json                     # named prototype starting points
  presentation.json              # prototype device and surround color
pages/<page-slug>/
  page.json                      # { "id": "n_…", "name": ..., "order": N }
  page.svg                       # the page's tree: element order, ids, names, geometry, text  <- edit this
  page.css                       # the page's styling, one rule per node id   <- edit values here
  nodes.json                     # the complete node records, keyed by bare node id — editable JSON
  map.json                       # node id -> name and world bounds for outside tools — generated
components/<component-slug>/     # a component without variants
  def.json                       # component definition (id, root, name)  — do not hand-edit
  master.svg                     # the component master's tree              <- edit this
  master.css                     # the master's styling, one rule per node id  <- edit values here
  nodes.json                     # the master's node records — editable JSON
components/<set-slug>/           # a component WITH variants: one folder
  set.json                       # its axes, values and default variant    — do not hand-edit
  <variant-slug>/                # one per variant, named by its values (primary-hover)
    def.json                     # the variant's definition               — do not hand-edit
    master.svg                   # the variant master's tree                <- edit this
    master.css                   # the variant's styling                    <- edit values here
    nodes.json                   # the variant's node records — editable JSON
assets/index.json                # asset sizes and full SHA-256 digests
assets/<family>/<AssetId>.<ext>  # shared binary assets, one folder per family:
                                 #   images/ video/ audio/ models/ svg/ fonts/ other/
previews/  exports/              # generated output — git-ignored, never an input
```

A converted legacy project may also hold `fnx.d.ts`, `.prettierrc.json` and
`.prettierignore` — editor support for `.fnx` sources; they are harmless here.

A component with variants (a component set) is ONE folder: never create a
top-level `components/<slug>/` per variant. Variants are made, added, removed
and renamed with the canvas ops (`combine_variants`, `add_variants`,
`remove_variant`, `rename_component`), and the app places their folders.

Directory names under `pages/` and `components/` are human-readable slugs of
the design's name (two pages named the same get `-2`, `-3` suffixes). The
design's *identity* lives in the JSON header and root SVG element:
`page.json`'s `"id"`, `def.json`'s `id`, and the root element's `id` must
identify the same node. Renaming the folder is not how you rename a page —
edit the root element's `data-name` attribute and the app re-derives the
folder name on the next save.

Instances link to their component by id inside `nodes.json`, and the SVG shows
the expanded result as derived content. Rename components, and build or change
variant sets, with the canvas ops below (`rename_component`,
`combine_variants`, `add_variants`, `remove_variant`, `arrange_variants`); the
app then rewrites `def.json`, `set.json` and every affected design together.
Do not hand-rename a component in `def.json`.

## Editing the web sources

A design's SVG (`page.svg` / `master.svg`) is its readable tree. Each scene
node is one element whose `id` is the node id in display form (`n_…`) and
whose `data-name` is the layer name; children nest in render (z) order. The
design's styling is in the stylesheet beside the SVG (`page.css` /
`master.css`), one rule per node, selected by that same id. The root
`design.css` imports every design stylesheet and is where project-wide rules
go; where both set the same property, the design's declaration wins. The
neighboring `nodes.json` holds every node's complete record (keyed by the
bare 26-character id), so nothing is lost when a property has no SVG/CSS
spelling yet.

On load the records are read first, then the parsed SVG and CSS fields win
over them. Edits inside this emitted dialect survive load and the next save:

- **Rename a layer** — change its `data-name="…"`.
- **Edit text** — change a text element's content.
- **Move / resize** — change the element's geometry attributes (`x`, `y`,
  `width`, `height`, `transform`, a path's `d`).
- **Restyle** — change a declaration value in the node's rule in the design's
  stylesheet, or swap a literal for `var(--token, literal)` to bind a
  variable. The
  literal inside a `var()` is the token's resolved value under the active
  modes.
- **Reorder** — change an element's position among its siblings.
- **Auto layout** — intent lives on the frame's CSS rule as `--fanta-layout`,
  `--fanta-gap` and `--fanta-padding`. Edit the intent and the app re-solves
  the children on load: solved coordinates written into the SVG are derived
  for auto-layout children, so change the rule, not the children's numbers.
- **Everything else** — gradients beyond the emitted linear/radial dialect,
  per-run rich text, bindings, component structure, instance overrides,
  metadata — is edited in `nodes.json`; keep each record's id key.

The writer canonicalizes on the next save, like a formatter: your values
survive, your whitespace does not.

### Derived output — leave it alone

Some of the SVG is derived and ignored (never applied back) on load:

- `<defs>` entries with ids ending `-grad` or `-mask`, and the `url(#…)`
  paints referencing them: gradient edits go through `nodes.json`.
- Stacked-fill clones (`<id>-f1`, `-f2`, …): only a clone's `fill` is read;
  its mirrored geometry is regenerated.
- Instance content marked `data-virtual="true"`: it is expanded from the
  component master and carries no node ids. Edit the master, or the
  instance's overrides in `nodes.json`.
- A boolean node's flattened outline: its operands live in `nodes.json`.

## Guardrails

- Keep every file well-formed (XML, CSS, JSON). If a design's SVG cannot be
  parsed, the design still loads from `nodes.json` and the problem is
  reported — but the broken edit is overwritten on the next save.
- Preserve each element's `id` and the matching record key in `nodes.json`.
  To add or duplicate nodes, prefer the canvas ops below; a hand edit outside
  the dialect above lands in `report.json` rather than being guessed at.
- `tokens.css`, `pages.js`, `map.json`, `report.json`, `index.html`,
  `viewer.js`, `canvas.js` and `editor.js` are regenerated on every save.
  Edit variable values in `doc/variables.json` (or with the variable ops),
  never in `tokens.css`. Serving the folder with `script/serve-project`
  turns the viewer into an editor that saves through the same writer.
- Assets are shared **by reference**: they live under `assets/<family>/` and
  are named by content id. `assets/index.json` records full SHA-256 digests
  and sizes. Reference assets by id; never paste binary data inline.
- `previews/` and `exports/` are generated; they are never read back.
- `.fanta-transaction/` is a temporary recovery journal. If a save stops
  midway, opening the project replays it. Leave it for the editor to recover.

## Driving the open canvas over MCP

While the project is open in Fanta, a local MCP server exposes **the design
canvas that is focused right now**. It is on by default; it is turned off with
`"fanta_live_mcp": { "enabled": false }` in settings.

- **Connecting.** In Fanta, run the **Connect External Agent** command (Help
  menu, or the command palette). It copies a ready-to-paste
  `claude mcp add --scope project --transport stdio fanta -- /path/to/Fanta --mcp-stdio`
  command to the clipboard, and shows the equivalent `[mcp_servers.fanta]`
  snippet for the trusted project's `.codex/config.toml`. Use the exact copied
  command so its executable and instance data directory are correct. Codex
  and Claude chats launched inside Fanta receive the bridge automatically.
- **How the transport works.** The server listens on a Unix socket in a private
  temp directory and advertises the path in
  `~/Library/Application Support/Fanta/fanta_live_mcp.json` (the platform data
  directory elsewhere) as `{"socket": "…/mcp.sock", "pid": 1234}`.
  `fanta --mcp-stdio` reads that file and bridges stdio to the socket. The file
  is published atomically after startup and removed on clean shutdown. Anything
  reading it directly must still check that `pid` is alive before trusting
  `socket`, in case the app crashed.

### Canvas tools

**`get_editor_state`** — `{ empty_space?, page? }`, both optional. Returns the
project name and `project_root`, every page (`index`, `name`, root node id,
node count, `source` path, and which one is `active`), `active_page_bounds`,
the `components` (id, name, root, source), the current `selection` ids and
`selection_bounds`, the `viewport`, `total_nodes`, whether the canvas
`is_editable` and is `dirty`, and a short `hints` list. Pass
`empty_space: [width, height]` to also get `empty_space: {page, x, y, width,
height}` — a free top-left for a new frame of that size, to the right of or
below the page's content. Call it first: the page indices and node ids it
returns are what every other tool takes.

**`get_guidelines`** — takes no arguments. Returns Fanta's design guidelines
for agents (coordinates, frames vs groups, auto layout, spacing and type
scales, naming, components, the working method, and when to edit the source
files instead). Read it once per session before designing.

**`check_project`** — takes no arguments. Returns everything wrong with the
project's files on disk as a JSON array of findings (`severity`, `code`,
`file`, `line`, `column`, `node_id`, `message`), the same output as
`fanta-check <project> --json`. Empty means clean. Run it after you edit
project files directly, and before you tell the user a file edit is done.

When it reports findings, repair the files instead of working around them.
Change only the files a finding names, then run the check again. Fanta keeps
a snapshot of the project from before and after every save in
`.fanta/history.git`, and the user restores one in the app with File >
Restore Snapshot. Never run `git` against `.fanta/history.git` yourself, not
even to read: that directory comes with the project folder, and its settings
can make git run programs. Read the last good version of a file from the
user's own git repository when there is one. Never invent a node id or write
a `nodes.json` record by hand: take them from the last good version, or make
the change in the app. The `fanta-repair` skill has the repair for each
finding code.

**`batch_get`** — `{ ids?, page?, depth?, include_geometry?, detail? }`. With
`ids`, returns those nodes' editable style (`detail: "style"`, the default) in
the ops' own vocabulary — `bounds`, `fills`, `strokes`, `effects`,
`auto_layout`, `layout_child`, `constraints`, `text`, `bindings` — so a value
you read can be sent back in an op unchanged; `detail: "raw"` returns the
internal record instead. Without them it lists one page's tree in
compact form, where `page` is a page *index* (default: the active page), `depth`
limits how many levels of children come back (default 2; a cut-off node reports
`child_count`), and `include_geometry: true` adds world-space bounding boxes.
Each listed node carries its id, kind and name plus kind-specific facts: a
frame's `size` and `auto_layout` mode, a text's `text` and `font`, a shape's
first solid `fill`, an instance's `component` name. With `detail: "style"` each listed node
also carries its full style.

**`batch_design`** — `{ ops, label? }`. Applies `ops` in order as **one undo
step**, named by `label` (default `"MCP edit"`). If any op fails the whole batch
rolls back and the error names the op that failed; created ids come back in
`created`. Every `x`/`y` is a world coordinate (px, y down) of a node's
top-left corner, and every `id` is an exact node id. Each op is an object
tagged by `"op"`:

- `create_node` — `node_type` (`"frame"`, `"rectangle"`, `"ellipse"` or
  `"text"`), `x`, `y`, `width`, `height` (all required), plus optional `parent`
  (a frame id; omit to place on the active page), `name`, `fill` (`"#RRGGBB"`
  or `"#RRGGBBAA"`; the glyph color for text), `text` and `font_size`.
- `create_image` — `source` (a `data:image/…;base64,…` URI or raw base64 of
  encoded PNG/JPEG/WebP/GIF bytes; `http(s)` URLs are *not* fetched), `x`, `y`,
  plus optional `parent`, `name`, `width`/`height` (give one and the other
  scales to preserve aspect; give neither for the natural pixel size) and `meta`
  (JSON stored in the node's metadata, e.g. generation provenance). The bytes
  become a project asset under `assets/images/` on the next save.
- `create_instance` — `component` (a component id, or its name when unique),
  `x`, `y`, optional `parent` and `name`. The instance takes the master's size.
- `set_props` — `id` plus only the fields you are changing: `name`, `x`, `y`,
  `width`, `height`, `opacity` (0.0–1.0), `fill`, `corner_radius`, `text`,
  `hidden`, `locked`.
- `set_stroke` — `id`, optional `color`, `width` (`0` removes the stroke),
  `align` (`"inside"`, `"center"`, `"outside"`), `sides` (`[top, right, bottom,
  left]` widths, e.g. `[0, 0, 1, 0]` for a bottom border), `dash` (`[on, off]`),
  `cap` (`butt|round|square`) and `join` (`miter|round|bevel`). Creates the
  stroke if absent.
- `set_shadow` — `id`, optional `color`, `x`, `y`, `blur`, `spread`; edits or
  adds the drop shadow. `remove: true` deletes every drop shadow.
- `set_effects` — `id`, `effects`: the whole stack, bottom first. Shadows are
  `{kind: "drop_shadow"|"inner_shadow", color?, x?, y?, blur?, spread?}`; blurs
  are `{kind: "layer_blur"|"background_blur", radius}`. `[]` removes them all.
- `set_fill` — `id`, `paints`, bottom first: `{kind: "solid", color}`,
  `{kind: "linear", from?, to?, stops: [{position, color}]}`,
  `{kind: "radial", center?, radius?, stops}` (points in the node's 0–1 box) or
  `{kind: "image", source, fit?}`. Frames and shapes; text color is
  `set_text_style`.
- `set_constraints` — `id`, optional `horizontal`
  (`left|right|left_right|center|scale`) and `vertical`
  (`top|bottom|top_bottom|center|scale`): how the node follows a resized
  parent outside auto layout.
- `create_shape` — `shape` (`line|polygon|star|path`), `x`, `y`, `width`,
  `height`, optional `points` (polygon sides / star points), `inner_ratio`,
  `path` (SVG `d` in the shape's own box), `fill`, `stroke`, `stroke_width`.
- `set_text_style` — `id` plus optional `font_family`, `font_weight`
  (100–900), `font_size`, `line_height` (multiple of the size),
  `letter_spacing`, `align` (`left|center|right|justify`), `color`.
- `set_auto_layout` — `id`, `direction` (`"horizontal"`, `"vertical"`,
  `"grid"` or `"none"` to turn it off), optional `gap`, `padding` (`[all]`,
  `[vertical, horizontal]` or `[top, right, bottom, left]`), `align_items`
  (`start|center|end|stretch|baseline`) and `justify`
  (`start|center|end|space_between|space_evenly`).
- `set_index` — `id`, `position`: `"front"`, `"back"`, `"forward"`,
  `"backward"` or `{"index": n}` (0 = bottom) among the current siblings.
- `rotate` — `id`, `degrees`: absolute angle about the node's centre.
- `align` — `ids`, `edge` (`left|center_x|right|top|center_y|bottom`): aligns
  two or more nodes to their combined bounds, or one node to its parent frame.
- `distribute` — `ids` (three or more), `axis` (`"horizontal"` or
  `"vertical"`): equal gaps, outer nodes fixed.
- `group` / `frame_selection` — `ids`, optional `name`: wrap the nodes in a new
  group (no clipping) or a new frame sized to their bounds; the new id is in
  `created`. `ungroup` — `id`: dissolves a group/frame and reports the freed
  `children`.
- `duplicate` — `id`, optional `dx`/`dy`: deep-copies the node one slot above
  the original; the copy's id is in `created`.
- `create_component` — `id` of a frame or group: makes it a component master
  in place and reports the `component` id.
- `componentize` — `ids` of look-alike layers: the first becomes the master
  and the others are replaced in place by instances that override whatever
  they changed (text, fills, hidden layers, other properties). Copies must have
  the master's structure. Reports the `component` and the new `instances`.
- `reparent` — `id`, optional `parent` (omit to move to the active page root)
  and optional `index` among the new siblings (0 = bottom; omit to append on
  top). The node keeps its world position.
- `delete` — `id`; removes that node and its whole subtree.
- `select` — `ids`, replacing the editor selection.
- `set_viewport` — optional `center` (`[x, y]`) and `zoom`.

**`get_design_system`** — optional `collection` (exact id or unique name),
`offset`, `limit` (up to 200), `include_bindings`. Inspect existing component
properties, variant sets, collections, modes and typed variable values first.

**`prepare_design_asset`** — `{ kind: "image" | "svg", prompt, preferred_model? }`.
Opens the image or SVG generation composer with that prompt as a draft for the
user to review. It never submits a generation or spends credits; use it when
the user asks for an asset, then place the result once they generate it.

Variables are real undoable ops: `create_variable_collection` (`name`, `modes`),
`add_variable_mode`, `create_variable` (`collection`, `name`, `kind`, primitive
`value`, and `options` for an enum), `set_variable_value` (`variable`, `mode`,
`value`), `set_variable_options` (`variable`, `options`), `set_variable_mode`
(`collection`, optional `mode`/`frame`), `bind_variable` / `unbind_variable`
(`id`, `property` such as `{ "prop": "fill_color", "index": 0 }` or
`{ "prop": "image_fill", "index": 0 }` for an image variable).
Variable kinds are `color` (hex), `float` (finite number), `string`, `boolean`,
`typography` (a TextStyle object), `enum` (one of the variable's option names,
also bindable to text content) and `image` (a project asset id, or null).
Aliases use `{ "alias": "exact variable id or unique name" }`.
Create foundations before components and prefer returned ids.

A component with variants is ONE variant set: a frame named after the
component holding every variant's master, laid out as a grid of their values,
like a Figma component set. Name each master after its values
(`Variant=Primary, State=Hover`), then `combine_variants` them (`ids`, `name`
such as "Button") to get one axis per property. `add_variants` (`set`, `ids`)
grows a set (new axes and values extend it; existing variants take `Default`
on a new axis and are renamed to match), `remove_variant` (`id`) takes one
out, `arrange_variants` (`set`) puts every variant back in the set's frame and
re-grids it, and `rename_component` (`component`, `name`) renames a component
or set. Other component ops: `create_component_property` (`component`, `kind`, optional `name`),
`bind_component_property` (`component`, descendant `id`, `target` field,
optional exposed `property`) and `set_instance_property` (`id`, `property`,
primitive `value`). Variant sets can be instanced by id; Variant property
values select the named member. Inspect the returned property schema.

`set_auto_layout` also accepts primary/counter `*_sizing` (`fixed`/`hug`),
`min_size`/`max_size` ([width,height], null clears an axis), `wrap` and `counter_gap`.
`set_layout_child` accepts `grow`, `align_self`, `absolute`; positive grow fills
the parent’s primary axis. `set_grid_layout` — `id`, `columns` and optional
`rows` (tracks: a px number, `"1fr"`/`"2fr"`, or `"auto"` to hug), `gap`,
`row_gap` — makes the frame a grid; children fill cells row by row, and
`set_layout_child` `column`/`row` (0-based), `column_span`/`row_span`,
`cell_horizontal`/`cell_vertical` (`start|center|end`) pin one, `auto_place`
unpins it. `set_text_style.sizing` is `fixed`, `auto_height` or
`auto_width`. A centered button: horizontal layout, center justify/align_items,
Hug axes, padding [8,16], min_size [128,48], auto-width label. A wrapping card:
vertical Hug height, fixed width, Stretch children and auto-height paragraphs.

Gradients beyond the emitted SVG dialect and per-run rich text still require
source editing. For those, edit the page's `nodes.json` records with your
normal file tools and let the canvas reload — that edit is also a reviewable
git diff, which a `batch_design` call is not until the editor saves.

**`get_screenshot`** — `{ page?, node?, max_dimension? }`, all optional. Renders
a PNG of the active page, of another page by index, or of a single node's region,
capped so the longer side is at most `max_dimension` pixels (default 1024). Use
it to check your own work before telling the user it is done.

**`read_fnx_source`** — `{ path?, offset?, limit?, max_bytes? }`. Omit `path`
for the project `root` and the list of its source files; pass a project-relative
path (for example `pages/<page-slug>/page.svg`) for that file's text, returned
in slices (64 KiB by default) with `total_lines`, `total_bytes`, `truncated` and
a notice naming the next slice's arguments. Paths that escape the project
root are rejected. This tool only reads — write with your own file tools. On a
document that has never been saved it fails with *the document has no on-disk
Fanta project yet; save the canvas once to materialize one*.

**`import_image`** imports a generated image from a local `path`, `url`, or
base64 `source` into the saved project asset library and returns its asset id
and file path. Use those references in source edits. Generated image blocks
returned by MCP tools are imported automatically when possible; an import
failure is shown in chat.

**`list_comments`** reads a page's unresolved comments, each with its
`resolved_world` pin position. **`reply_comment`** posts an attributed agent
reply to an exact comment id; resolve only after verifying the requested
work. **`add_comment`** places a new comment: anchor it to a layer with
`node` (and an optional `offset` in the layer's units) so the pin follows the
layer, or give a `world` position; review findings carry `severity` (info,
minor, major, blocker), `category` (layout, typography, color, accessibility,
consistency, content, interaction, motion, other), the run's
`review_run_id` and, when a concrete change would address them, a
`suggested_fix` with `summary` and content-editing `batch_design` `ops`.
Omit `select` and `set_viewport` from suggested fixes because they are not
undoable. Review mode reads
designs, posts findings and replies to comments without changing scene
content. Plan mode is read-only.

**`report_agent_activity`** reports a stable agent id, mage name, action,
page/node/world focus, `source_path` and `workspace` (`canvas`, `variables`,
`code`). Choose a mage name such as Merlyn, Morgana, Cornelius or Severus.
Use the same name throughout the task. The user can follow that agent across
source-file tabs and editor workspaces. Report the actual working location
at every visible milestone. External MCP agents must reuse the same identity
in `batch_design.activity` so each streamed placement stays attributed to
that agent. Set `active: false` when finished.

### Visible progress

Build one component or one coherent screen section at a time. Prefer native
canvas operations, which paint each edit gradually. For source edits, save a
complete, valid milestone before continuing. Show each new component on the
current page or open its own page/file tab, focus it, and place a representative
instance before building the next component. Do not build a hidden component
library before showing the screen. Give delegated agents the same visibility
requirements and the user's reference attachments. Let actual edits drive
cursor positions and highlights; report file/workspace focus when switching.

## Creating animations

Authored animation data lives in `doc/motion.json`, separately from page
nodes. Read the existing JSON library before adding clips, tracks and
keyframes targeting exact node ids. Preserve existing identities and verify
multiple `get_screenshot` samples using `motion_clip` and `playhead_ms`
after saving, then check playback in the Motion workspace when available. `motion/<slug>/` directories
are index stubs; their presence alone does not create playable animations.
Besides `duration_ms` and `tracks`, a clip may set `fps`, `loop_mode`
(`once`, `repeat`, `ping_pong`), `scope` (the stage frame it animates),
`background` (a hex backdrop) and `transform_origins` (per node id, the pivot
rotation and scale turn about as a fraction of its bounds; `[0.5, 0.5]` is the
centre). Rotation keyframes are radians; the portable motion spec that exports
read uses degrees and seconds.

The built-in Fanta agent uses the same surface through its native tools
`design_state` (= `get_editor_state` + `batch_get`, with `empty_space`),
`design_edit` (= `batch_design`), `design_screenshot` (= `get_screenshot`) and
`place_generation` (download an image URL and place it as a `create_image`),
`import_project_image` (save an image without creating a layer),
`design_comments`, and `report_agent_activity`.

### When no canvas is open

Every one of these tools fails with *no design canvas is open; open a .fig file
or Fanta project in Fanta first* unless a design canvas is focused in the app.
You can continue editing the actual source files without an open canvas.
For visual verification, open the project in Fanta or report the specific
verification limitation. Do not replace authorized file edits with a
ready-to-paste code block merely because live canvas access is unavailable.

## Saving, reloading, and checkpoints

Native Full Access initializes Git when needed at the verified active Fanta
project root in a trusted local worktree, creates a `codex/fanta-...` task
branch, and saves durable before/after project snapshots under
`refs/fanta/checkpoints/`. The temporary snapshot index preserves user staging
and dirty changes. Save source progress and verify the design; create normal
commits only when requested. External agents should preserve user changes
when creating task branches and checkpoints.

## Saving, reloading, and committing

The two directions have different latencies, and mixing them up is the usual way
to commit a broken tree:

- **You edit a source file; the canvas follows.** The editor watches this
  directory and reloads roughly **300 ms** after a burst of external writes
  settles, so a multi-file rewrite lands as one reload rather than several.
  An unloadable file keeps the old canvas and surfaces a diagnostic instead.
- **The canvas edits; the files follow.** Canvas edits — including everything
  `batch_design` does — are held in the editor's document until it saves, so
  treat the on-disk tree as *behind* the canvas until you have checked. Cmd-S
  saves immediately; the editor may also save on its own about a second after
  the last edit. Never assume either has happened.

`get_editor_state`'s `dirty` field is how you check: while it is `true` the
editor is still holding changes that have not reached disk, and re-reading the
files will show you the state *before* those edits.

Saving updates only changed project files and keeps each design's SVG, CSS
rules and `nodes.json` in step. After an edit, let the editor save before
`git add`. Committing while `dirty` is `true` can capture source and records
from different revisions.

## Finding the node the user means

When the user says "the selected frame" or "this button", call
`get_editor_state` and read `selection` — those are the node ids the canvas has
selected right now, and `batch_get` turns them into names, geometry and parents.
If the app is not running there is no live selection to read: ask the user for
the **layer name** (the `data-name="…"` attribute) or the page name and find
it in the relevant `page.svg` / `master.svg`, or in `map.json`. Names are not
unique, so when several elements share one, confirm the match by its parent
frame, position or surrounding text before editing.
