# Working on this Fanta design project

This directory is a Fanta *design project*: a Figma-class design stored as
editable source files. Each page and each component master is one FNX file
(`page.fnx`, `master.fnx`) with its styles beside it (`page.fss`, `master.fss`),
and everything else is JSON. **The design is the source of truth.** Editing these files edits the design. When this project is
open in the editor, saving your edits to these files updates the canvas about
300 ms later, and edits made on the canvas save back to these same files. So
working here as a text agent *is* the design-to-canvas loop — no export step.
The web files (SVG, CSS, HTML and a browser viewer) are an export, written
outside the project (see *Web export* below).

If Fanta is running with this project open you also have a more direct route: a
live MCP server that reads and edits the focused canvas. Prefer reading and
editing the actual project source files for building and changing designs.
Use the live canvas tools to inspect progress, check screenshots, and perform
operations that require editor state. Try available tools before claiming
missing access. Read *Driving the open canvas over MCP* below and call
`get_guidelines` before designing.

## Write little FNX, once

1. **Write plain attributes, and leave out everything that has its default value.** No JSON for layout, colors, text or borders, and no `id`, `opacity` or `blend_mode`. Inside a layout, leave out `x` and `y`. Fanta works out the size of text and fills in the rest. This is a complete screen:

   ```jsx
   <Frame name="Team" layout="column" gap={16} padding={[96, 24, 24, 24]} width={390} height={844} background="#FFFFFF">
     <Text content="Your team" font_size={24} font_weight={600} color="#111827" />
     <Frame layout="row" gap={8} align="center" width="fill" border_bottom="1 #E5E7EB">
       <Rect width={40} height={40} corner_radius={20} fill="#E5E7EB" />
       <Text content="Ana Ruiz" color="#374151" />
     </Frame>
   </Frame>
   ```

   Where the project has tokens, use them in the same places: `background="$Theme/surface"`, `border="1 $Theme/line"`, `color="$Theme/text"`, `typography="$Type/Body"`, `corner_radius="$radius/md"`. *Plain attributes* below has them all.
2. **Use `layout` for rows, columns and grids**, not a position on every layer. A frame with a `layout` fits its content on each axis you give no size for. That holds when you copy a picture too: measure the gaps and the padding, not where each layer starts. Give positions only to what really floats.
3. **Put styles in `page.fss`**, by layer name, and repeat only names: see *Styles in a stylesheet* below. The example above then keeps its names, words and structure, and nothing else.
4. **Write the whole page in one go**, both files, then check it. Don't write a script that writes FNX, and don't build a page one canvas command at a time.
5. **Components:** write the masters as ordinary frames on the page, all in that one file, with a variant named by its values (`Variant=Primary, State=Hover`). Then one `batch_design` call turns them into components: `create_component` for each frame and `combine_variants` for each set. `batch_get` with `depth` 1 gives their ids. In the same call give the set its properties: `{"op": "create_component_property", "component": "Button", "kind": "text", "name": "Label", "layer": "Label"}` binds it to the layer named `Label` in every variant, and the words there become the default. So name that layer the same in all of them.
6. **A large kit:** never search its files. `get_design_system` with `search` finds components by the words in their name, their set and their page, such as `"darkest button accent"`. It lists each set once with its axes, its properties and, once 24 or fewer match, its variants. `|` finds several at once: `"icons brush | icons crop | icons hand"`. Leave an instance's size out: it takes its component's and grows with its text. Give only `width` to change only that.
7. **Set an instance through its properties**, not by overriding layers: `prop_values={{"<id of Label>": {"kind": "string", "value": "Share"}, "<id of Icon ?>": {"kind": "boolean", "value": false}}}`. It is shorter and the instance stays that component in the code. To recolor an icon, override the fill of its one layer. `"target_path": []` is the component's own outer frame.

## Safe FNX edits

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

FNX is JSX. A value that is not plain text or a number is JSON, with every
object key double quoted, nested ones too: `style={{"underline": true}}`.
JavaScript objects with unquoted keys do not parse. Read the existing source
before editing. Save only complete documents with balanced tags and complete
JSON values.
Parser diagnostics are repair instructions: correct the candidate and retry,
without force-saving an incomplete draft. Native and ACP file tools validate
managed FNX before saving; external file agents can call `validate_fnx_source`
with a complete candidate before writing it, and `check_project` after.

## Directory layout

```
fanta.json                       # project manifest (format tag, versions, ids) — do not hand-edit
fnx.d.ts                         # project-local FNX tag and property types for editor tooling
.prettierrc.json                 # FNX-safe Prettier defaults; user-editable
.prettierignore                  # keeps formatters away from .fnx; user-editable
doc/
  metadata.json                  # title + timestamps
  variables.json                 # design variables / tokens and their modes
  active_modes.json              # which mode is active per variable collection
  styles.json                    # shared styles
  asset_library.json             # names and kinds of the project's media
  motion.json                    # animation clips, tracks, and keyframes
  flow_start.json                # prototype start page (or null)
  flows.json                     # named prototype starting points
  presentation.json              # prototype device and surround color
pages/<page-slug>/
  page.json                      # { "id": "n_…", "name": ..., "order": N }
  page.fnx                       # the page's node tree as readable source  <- edit this
  page.fss                       # the styles its layers share, by name     <- edit this
  page.ids.json                  # id/order sidecar kept in sync            — do not hand-edit
components/<component-slug>/     # a component without variants
  def.json                       # component definition (id, root, name)  — do not hand-edit
  master.fnx                     # the component master's tree as source    <- edit this
  master.fss                     # its styles                               <- edit this
  master.ids.json                # id/order sidecar kept in sync            — do not hand-edit
components/<set-slug>/           # a component WITH variants: one folder
  set.json                       # its axes, values and default variant    — do not hand-edit
  <variant-slug>/                # one per variant, named by its values (primary-hover)
    def.json                     # the variant's definition               — do not hand-edit
    master.fnx                   # the variant master's tree as source      <- edit this
    master.ids.json              # id/order sidecar kept in sync            — do not hand-edit
assets/index.json                # sizes and full SHA-256 digests of the managed assets
assets/<family>/<AssetId>.<ext>  # media the editor and importers add, one folder per family:
                                 #   images/ video/ audio/ models/ svg/ fonts/ other/
fonts/                           # font files the project uses (.ttf .otf .ttc .otc) — yours
previews/  exports/              # generated output — git-ignored, never an input
```

Images, video and sound you add by hand can live anywhere in the project, for
example `images/`, and are linked by their path (see *Images, video, sound and
fonts* below).

A component with variants (a component set) is ONE folder: never create a
top-level `components/<slug>/` per variant. Variants are made, added, removed
and renamed with the canvas ops (`combine_variants`, `add_variants`,
`remove_variant`, `rename_component`), and the app places their folders.

Directory names under `pages/` and `components/` are human-readable slugs of
the design's name (two pages named the same get `-2`, `-3` suffixes). The
design's *identity* lives in the JSON header and root source element: `page.json`'s
`"id"`, `def.json`'s `id`, and the root element's bare ULID must identify the
same node. Renaming the folder is
not how you rename a page — edit the root element's `name` attribute and the
app re-derives the folder name on the next save.

Pages name the components they instance (`<Instance component="Button">`), so
renaming a component in `def.json` breaks every page that names it. Rename
components, and build or change variant sets, with the canvas ops below
(`rename_component`, `combine_variants`, `add_variants`, `remove_variant`,
`arrange_variants`); the app then rewrites `def.json`, `set.json` and every
page that names the component together.

## The `.fnx` language

A `.fnx` file is the readable, JSX/TSX-style source of one page or component
subtree. It opens with `// @generated fanta source …` — treat it as generated
source you may edit, not as a file to reformat. Each scene node is one JSX
element:

- The **tag** is the node kind: `Frame` (group/frame), `Vector` (shape),
  `Text`, `TextPath`, `Image`, `Video`, `Audio`, `Model3D`, `Boolean`,
  `NodeGraph`, `AiArtifact`, `Instance` (a component instance), `Embed`. Two
  **authoring shorthands** also parse: `<Rect width={100} height={50} …/>` and
  `<Ellipse width={64} height={64} …/>` — each is sugar for a `<Vector>` with
  the equivalent generated `path`, and simple shapes print back in the sugar
  form. Give a sugar tag `width`/`height` (required) plus any normal vector
  attributes (`fills`, `strokes`, `corner_radius`, `x`, `y`, …); do not give
  it an explicit `path`.
- **Attributes** are the node's fields, verbatim. String attributes render as
  `name="Header"`; everything else renders inside braces, e.g. `opacity={1.0}`,
  `x={280.0}`, `corner_radius={2.0}`. Nesting is by hierarchy: an element's
  children are its child nodes, in render (z) order.
- **Colors** are `"#RRGGBB"` in a plain attribute (below) and
  `fnxColor("#RRGGBB")` inside JSON, or eight digits when not fully opaque.
- **Components by name**: `<Instance component="Button" />` references the
  component named "Button" (a bare 26-character id is also always accepted).
  If two components share a name, the id form is required — the app prints
  ids for ambiguous names.
- **Design tokens by path**: `"$Collection/Name"` in a plain attribute, or in
  `bindings` for a property without one: `bindings={{"opacity": "$Theme/dim"}}`.
  The tokens themselves are defined in `doc/variables.json`.
- A typo in an attribute name, component name, or token path is reported with
  a `line:column` error and a suggestion.

A short real snippet:

```jsx
<Frame id="00000000000000000000000001" name="Header" layout="row" gap={16} padding={[24, 48]} align="center"
       background="$Theme/surface" border_bottom="1 $Theme/line" corner_radius={2.0} width={1280} height={96} x={-734.0} y={-491.0}>
  <Text id="00000000000000000000000002" name="Title" content="Little Lemon" font_size={64} font_weight={700} color="#1E1E1E" />
</Frame>
```

### Plain attributes

Write layout and style with these, one value each, not with the JSON structs:

| On | Attribute | Values |
| --- | --- | --- |
| `Frame` | `layout` | `"row"`, `"column"`, `"grid"` (tracks in `grid`), `"free"` |
| | `gap`, `padding` | `{8}`; padding also `{[vertical, horizontal]}` or `{[top, right, bottom, left]}` |
| | `justify` | `"start"`, `"center"`, `"end"`, `"between"`, `"evenly"` along the flow |
| | `align` | `"start"`, `"center"`, `"end"`, `"stretch"`, `"baseline"` across it |
| | `wrap`, `min_width`, `max_width`, `min_height`, `max_height` | `{true}`; a number |
| Every element | `width`, `height` | a number, `"fill"` (the parent's free space or its whole cross side) or `"hug"` |
| | `grow`, `align_self`, `absolute` | `{1}`, an `align` value, `{true}` |
| `Frame` | `background` | a color |
| Shapes | `fill` | a color or `"none"` |
| `Text` | `color`, `font_size`, `font_weight`, `font_family`, `line_height`, `letter_spacing`, `typography` | `typography` is a token such as `"$Type/Heading"` |
| Boxes | `border`, `border_top`, `border_right`, `border_bottom`, `border_left` | `"1 #E5E7EB"`: width and color, inside the box |
| Shapes | `stroke` | `"2 #111827"`, `"2 #111827 round"`: centered on the line |

A color is `"#RRGGBB"`, `"#RRGGBBAA"` or a token, `"$Collection/Name"`, which
also binds it. `corner_radius` takes a token too. A frame needs `layout` for the
others to mean anything; one without a `width` or `height` fits its content
there. The saved file uses the same spelling, with the size it worked out:
`width={58} height={32} hug="width"` hugs along its width. `"$Theme/surface
#FFFFFF"` is a token and the color last resolved from it.

What these cannot say goes in the JSON attribute, alone or beside them:
gradients and several fills (`background`, `fills`), several strokes, `effects`,
`style={{"underline": true}}`, `auto_layout={{"reverse_z": true}}`. Inside JSON a
color is `fnxColor("#RRGGBB")`.

### Styles in a stylesheet

Keep styles out of the layers: put them in the `page.fss` beside `page.fnx` (a
component's is `master.fss`). A rule names a layer, in lower case with dashes,
and styles every layer of that name:

```tsx
import "./page.fss";
…
<Frame name="Team" x={960} width={390} height={844}>
  <Frame name="Member row">
    <Rect name="Avatar" />
    <Text name="Member name" content="Ana Ruiz" />
  </Frame>
  <Frame name="Member row">
    <Rect name="Avatar" fill="#FDE68A" />
    <Text name="Member name" content="Bo Chen" />
  </Frame>
</Frame>
```

```css
.team { layout: column; gap: 16; padding: 96 24 24; background: $Theme/surface; }
.member-row { layout: row; gap: 12; align: center; width: fill; border-bottom: 1 $Theme/line; }
.avatar { width: 40; height: 40; border-radius: 20; fill: #E5E7EB; }
.member-name, .member-role { font-size: 14; color: $Theme/text; }
```

- The properties are the plain attributes above with dashes, `border-radius` for
  `corner_radius` and `text-align` for the `align` of a `Text`. Lengths have no
  unit, colors and tokens have no quotes.
- An attribute on a layer wins over its rule, so write only what differs.
- Give layers that look alike the same name, and join names that share a rule
  with a comma. There are no states or nested selectors.
- Position (`x`, `y`), text, images, `prop_values` and JSON attributes stay in
  the FNX.
- The canvas follows the same rules: changing one layer writes an attribute on
  it, and changing every layer of a name changes the rule.

Other attributes: `name`, `x`/`y` (position, see below), `opacity`,
`blend_mode`, `content` (Text), `path` (Vector), `asset` (media), `meta` (source
metadata like `figma_type`/`figma_id`). Component instances carry `component` (the
master's name or id), `overrides` (per-instance changes such as swapped text
or colors), `prop_values`, and `derived`/`local_size` (solver-computed
geometry).

### Coordinates

`x`/`y` are the node's translation in pixels relative to its parent (they are
the pure-translation part of the node's transform). Change them to move a node;
change `width` and `height` to resize. They stand for the document's `clip_size`
on a `Frame` and `local_size` on every other sized tag, and one of those already
on the element wins. The exception is `Vector`, whose `local_size` is the
SVG-viewport *clip* rather than the shape's geometry: `width`/`height` on a
`<Vector>` are ignored, so resize a vector by editing its `path`, or write it as
`<Rect>` or `<Ellipse>`, whose `width`/`height` make the path.

Leave out what follows from the rest. A `Text` without a size is as big as its
words, and with only a `width` it wraps in it and grows down. An `Instance`
takes each side you leave out from its component, an image from its own pixels.
Other media get a 200 x 100 box. The next save writes the size it worked out.

An auto-layout `Frame` fits its content on each axis it gives no size for, so
leave `width` and `height` out of rows and columns that should hug. Give one of
the two to fix only that axis.

A **new** element, one you write without an `id`, is laid out for you when the
project opens: inside an auto-layout frame its position comes from the layout,
and an `Instance` takes the size of its component with its own text in it. Leave
out `x`, `y` and an instance's `local_size` there instead of working them out.
To make an instance as wide as a vertical frame, give it
`width="fill"`.

### Text inside a component

Set what a component exposes, such as its label, an icon or a layer it can hide,
with `prop_values`, keyed by the property ids in its `def.json` or from
`get_design_system`:

```jsx
<Instance component="Button" prop_values={{"<id of Label>": {"kind": "string", "value": "Share"}, "<id of Icon ?>": {"kind": "boolean", "value": false}}} />
```

An instance set this way stays that component in exported code. To change a layer
the component does not expose, such as text in a component nested inside it, use
`overrides`. `target_path` lists the ids from the outer
component's `master.fnx` inwards: each nested `Instance`, then the layer. This
changes the label of a button inside a search bar, and hides its icon:

```jsx
<Instance component="SearchBar" name="Search" overrides={[
  {"target_path": ["<id of the Button instance in SearchBar>", "<id of the Text in Button>"], "target_prop": {"prop": "text_content"}, "value": {"kind": "text", "value": "Find"}},
  {"target_path": ["<id of the Icon in SearchBar>"], "target_prop": {"prop": "visible"}, "value": {"kind": "visible", "value": false}}
]} />
```

`"target_path": []` is the component's own outer frame, not its id.

Replace every default text that does not suit its new place, example text in
fields included. Never set a text to `""` to get rid of it: an empty text has no
height, so a box sized by it collapses to its padding. Hide the layer instead.

A node with rotation, scale, or skew shows a raw
`transform={[a, b, c, d, tx, ty]}` array instead of `x`/`y` — leave that
verbatim unless you mean to change the matrix. Writing BOTH `x`/`y` and
`transform` on one element is an error, not a merge.

### Stable node IDs

Every element the app wrote has a stable bare-ULID `id="…"`. Keep that id when
changing or moving an element; two elements with the same explicit id fail to
load. The neighboring `.ids.json` file is an id and order sidecar the editor
keeps in sync: never edit it, and a missing or damaged one is rebuilt from the
ids in the source.

## What you can do by editing `.fnx`

Editing the readable source changes the design directly. Each of these
survives the load and the next save:

- **Add a node** — write a new element, without an `id`, where it belongs in
  the design's `page.fnx` or `master.fnx`. The load gives it an id and the
  next save writes that id into the file. To duplicate an element, copy it and
  remove the `id` from the copy.
- **Remove a node** — delete its element.
- **Rename a layer** — change its `name="…"`.
- **Edit text** — change a `Text` element's `content="…"`; in an instance, see
  *Text inside a component* above.
- **Recolor** — change the color of `background`, `fill`, `color` or `border`.
- **Move / resize** — change `x` / `y` (and size-related attributes).
- **Reorder** — change an element's position among its siblings.

The writer canonicalizes the file on the next save, like a formatter: your
values survive, your whitespace and comments do not.

## Images, video, sound and fonts

Link a file in the project by its path, relative to the project root:

```jsx
<Image asset="images/photo.png" x={0} y={0} width={64} height={48} />
```

`Image`, `Video` and `Audio` take `asset`, and so does an image fill
(`{"kind": "image", "asset": "images/photo.png", "mode": "fill"}`). The load
reads the file, takes `natural_size` from it when the element has none, and
the save writes the same path back and leaves the file where it is. A path
must stay inside the project: an absolute path, a `..` segment, a URL or a
link that leaves the project is refused and never read
(`ref.asset_outside_project`). A missing file is `ref.missing_asset`: the
canvas shows a placeholder and the link is kept. The media the editor and the
importers add live in the managed store instead (`assets/<family>/`, named by
content id and listed in `assets/index.json`); an `asset` value that is such an
id refers to one. Never paste binary data inline into `.fnx`.

Fonts: put `.ttf`, `.otf`, `.ttc` or `.otc` files in `fonts/` and name their
family in a text style (`"font_family": "Brand Sans"`). They are loaded when
the project opens, in the editor and the engine, ahead of an installed font
with the same family name. A family that no project, bundled or installed
font provides is `font.substituted`, which names the font used instead.

## Guardrails

- Keep the JSX well-formed: balanced tags, valid attribute values. A design
  whose `.fnx` does not parse or load is left out with `design.unavailable`,
  the rest of the project opens, and saving leaves its files as they are until
  you repair them.
- Preserve each existing element's explicit `id` in `.fnx` and identity
  references in JSON. Inspect the current schema before editing JSON or
  manifest metadata. A JSON file parsing successfully does not prove its
  typed values and references are valid; run `check_project` (or
  `fanta-check <project>`) after editing.
- For **auto-layout** frames (those with a `layout`), the
  app solves child positions from the layout rules — set the auto-layout
  properties and let the solver place children rather than fighting it with
  manual `x`/`y`.
- `previews/` and `exports/` are generated; they are never read back.
- `.fanta-transaction/` is a temporary recovery journal. If a save stops
  midway, opening the project replays it. Leave it for the editor to recover.

## Web export

The web files — an SVG and a stylesheet per design, `index.html`, a viewer
and the browser canvas — are generated from the loaded design on demand:
`fanta-site --plain <project> <output>` writes them to a folder outside the
project or under its git-ignored `exports/`, and `script/serve-project`
serves such an export to a browser. They are never written into the project's
source folders and never read back as source, so edit the `.fnx` and JSON
here, not an export.

A project saved by an older Fanta as web files (`"storage": "web"` in
`fanta.json`, with `page.svg`, `page.css` and `nodes.json` per design) still
opens. Its next save writes FNX source and removes those files. A design that
does not load at that save keeps its web files until it is repaired.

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
user's own git repository when there is one. Never invent a node id: leave
it off an element you add, and take an existing element's id from the last
good version, or make the change in the app. The `fanta-repair` skill has
the repair for each finding code.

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
`search`, `offset`, `limit` (up to 200), `include_bindings`. Inspect existing
component properties, variant sets, collections, modes and typed variable values
first. In a large kit use `search` (`"darkest button accent"`: words of the name,
set or page) instead of reading files: it lists each variant set once, with its
axes, the variants that match and the properties an instance can set.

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
or set. `create_component_property` (`component`, `kind`, `name`, `layer`) gives a
component or a whole set a property and binds it to the layer of that name in
every variant: `{"op": "create_component_property", "component": "Button",
"kind": "text", "name": "Label", "layer": "Label"}`. Other component ops:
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

Gradients and per-run rich text still require source editing. For those,
read the page's `.fnx`, edit the file with your normal file tools, and let
the canvas reload — that edit is also a reviewable git diff, which a
`batch_design` call is not until the editor saves.

**`get_screenshot`** — `{ page?, node?, max_dimension? }`, all optional. Renders
a PNG of the active page, of another page by index, or of a single node's region,
capped so the longer side is at most `max_dimension` pixels (default 1024). Use
it to check your own work before telling the user it is done.

**`read_fnx_source`** — `{ path?, offset?, limit?, max_bytes? }`. Omit `path`
for the project `root` and the list of its source files; pass a project-relative
path (for example `pages/<page-slug>/page.fnx`) for that file's text, returned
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

Saving updates only changed project files and keeps the `.ids.json` sidecars
in sync. After an edit, let the editor save before `git add`. Committing
while `dirty` is `true` can capture source and sidecars from different
revisions.

## Finding the node the user means

When the user says "the selected frame" or "this button", call
`get_editor_state` and read `selection` — those are the node ids the canvas has
selected right now, and `batch_get` turns them into names, geometry and parents.
If the app is not running there is no live selection to read: ask the user for
the **layer name** (the `name="…"` attribute) or the page name and find it in
the relevant `page.fnx` / `master.fnx`. Names are not unique, so when several
elements share one, confirm the match by its parent frame, position or
surrounding text before editing.
