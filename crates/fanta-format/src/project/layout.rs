//! Path constants, the `fanta.json` project manifest, scaffolding, and the
//! small shared JSON/file helpers the read/write projections both use.
//!
//! Everything here is about the *shape* of a project directory (spec 09 §A.2);
//! the actual doc projection lives in [`super::write`] / [`super::read`].

use crate::error::{FormatError, Result};
use fanta_doc::{Doc, DocId, SCHEMA_VERSION};
use serde::{Deserialize, Serialize};
use serde_json::Value;
#[cfg(feature = "native")]
use sha2::{Digest as _, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) use super::write::with_project_read_lock;

/// Manifest file at the root of every project directory.
pub(crate) const FANTA_JSON: &str = "fanta.json";
/// Value of [`ProjectManifest::format`] — the tag that makes a directory a
/// Fantaisa project.
pub(crate) const FORMAT_TAG: &str = "fanta-project";
/// Current project *layout* version (independent of the doc `schema_version`).
///
/// v2 replaced one-JSON-file-per-node (`<design>/nodes/<id>.json`) with one
/// readable `.fnx` source file + an `.ids` sidecar per page/component. v1 trees
/// still read (the loader falls back to `nodes/`) and upgrade to v2 on the next
/// save (the writer prunes the old `nodes/` files).
///
/// v3 renamed the design directories from raw ids (`pages/n_<ULID>/`) to
/// human-readable slugs of the design's name (`pages/home-screen/`); identity
/// moved into the JSON headers (`page.json` gained `"id"`, `def.json` already
/// carried the `ComponentDef` id). v2 trees still read (the loader falls back
/// to parsing the directory name as the id) and upgrade to v3 dirs on the next
/// save.
///
/// **v4** marks name-based references in `.fnx` sources (`component="Button"`,
/// `$Collection/Name` token paths): the printer only emits names inside a
/// v4-tagged project, so a v3-era build never encounters source it cannot
/// resolve — its manifest gate refuses v4 outright instead of half-loading.
/// v3 trees still read; the next save upgrades them.
///
/// **v5** makes a component with variants one folder: a variant set is
/// `components/<set>/` with its own `set.json` and one folder per variant
/// (`components/button/primary-hover/master.fnx`), instead of every variant
/// in its own top-level `components/<slug>/` and all sets in
/// `components/sets.json`. v4 trees still read; the next save moves the
/// variants into their set's folder and removes `components/sets.json`.
pub(crate) const PROJECT_VERSION: u32 = 5;

pub(crate) const DOC_DIR: &str = "doc";
pub(crate) const PAGES_DIR: &str = "pages";
pub(crate) const COMPONENTS_DIR: &str = "components";
/// Layout v4 multi-kind roots (session architecture).
pub(crate) const GRAPHICS_DIR: &str = "graphics";
pub(crate) const PROTOTYPES_DIR: &str = "prototypes";
pub(crate) const MOTION_DIR: &str = "motion";
pub(crate) const AUDIO_DIR: &str = "audio";
/// Optional workspace source (synthesized when missing).
pub(crate) const WORKSPACE_FNX: &str = "workspace.fnx";
pub(crate) const ASSETS_DIR: &str = "assets";
pub(crate) const PREVIEWS_DIR: &str = "previews";
pub(crate) const EXPORTS_DIR: &str = "exports";
/// Per-design node directory (`pages/<id>/nodes/`, `components/<id>/nodes/`).
/// v1-only; v2 reads it as a fallback but never writes it.
pub(crate) const NODES_DIR: &str = "nodes";
/// v2 per-page design source + its id/index sidecar.
pub(crate) const PAGE_FNX: &str = "page.fnx";
pub(crate) const PAGE_IDS: &str = "page.ids.json";
/// v2 per-component master source + its id/index sidecar.
pub(crate) const MASTER_FNX: &str = "master.fnx";
/// The styles the layers of a page or a component master share, by layer name.
pub(crate) const PAGE_FSS: &str = "page.fss";
pub(crate) const MASTER_FSS: &str = "master.fss";
pub(crate) const MASTER_IDS: &str = "master.ids.json";
/// Page header file: `{ id, name?, order }`. The `id` (added in layout v3,
/// display form `n_…`) is the page's identity of record; v2 trees encoded it
/// in the directory name instead.
pub(crate) const PAGE_JSON: &str = "page.json";
/// Component master file: the `ComponentDef` JSON.
pub(crate) const DEF_JSON: &str = "def.json";
/// v4 component-set registry, `components/sets.json`. Read, never written
/// since v5 (each set keeps its own [`SET_JSON`]).
pub(crate) const SETS_JSON: &str = "sets.json";
/// v5: a variant set's definition, `components/<set>/set.json`.
pub(crate) const SET_JSON: &str = "set.json";
/// Graphics design header (layout v4); source names live in `fanta_fnx::artifact_file_names`.
pub(crate) const GRAPHICS_JSON: &str = "graphics.json";
/// Pseudo-page directory for orphan nodes — nodes whose parent chain reaches
/// neither a page root nor a component root. Underscore-prefixed so it can
/// never collide with a page directory: v3 slugs contain only `[a-z0-9-]` and
/// v2 id names (`n_…`) never start with an underscore.
pub(crate) const LOOSE_DIR: &str = "_loose";

pub(crate) const METADATA_JSON: &str = "metadata.json";
pub(crate) const ASSET_LIBRARY_JSON: &str = "asset_library.json";
pub(crate) const VARIABLES_JSON: &str = "variables.json";
pub(crate) const STYLES_JSON: &str = "styles.json";
pub(crate) const ACTIVE_MODES_JSON: &str = "active_modes.json";
pub(crate) const MOTION_JSON: &str = "motion.json";
pub(crate) const FLOW_START_JSON: &str = "flow_start.json";
pub(crate) const FLOWS_JSON: &str = "flows.json";
pub(crate) const PRESENTATION_JSON: &str = "presentation.json";

pub(crate) const GITIGNORE_NAME: &str = ".gitignore";
/// Derived/transient directories and OS noise stay out of history.
pub(crate) const GITIGNORE: &str = "previews/\nexports/\n.fanta-transaction*/\n.DS_Store\n";

/// Agent-guide file at the project root. Fanta's agent auto-loads it as a rules
/// file (`RULES_FILE_NAMES` in `prompt_store`), so seeding it teaches any AI
/// agent working the project how the format round-trips.
pub(crate) const AGENTS_MD_NAME: &str = "AGENTS.md";

pub(crate) const FANTA_SPEC: &str = r#"# Project design specification

This project-local specification records design intent. Update it as the brief becomes concrete. Direct user instructions, AGENTS.md and the selected agent mode take precedence. Preserve existing work and use this project’s actual foundations rather than assuming a generic style.

## Product and audience
- Product purpose and key task: to be defined from the brief.
- Intended audience, content and representative screen sizes: to be defined.
- Choose a coherent visual direction suited to the product; maintain established brand decisions.

## Foundations
- Define semantic palette roles such as surface, text, muted text, border, accent and status; check readable contrast.
- Define typography roles such as display, heading, body, label and caption. Preserve existing font choices when present.
- Use a consistent spacing scale with explicit container padding and gaps. Record chosen token values here as the design evolves.

## Layout and alignment
- Buttons: use a horizontal auto-layout frame, intentional padding/gap and requested alignment. Auto-width labels hug their text; minimum control dimensions belong to the container. Check label/icon alignment in screenshots.
- Cards: use nested rows/columns, stretch or fill children deliberately, and let auto-height paragraphs wrap at their assigned width. Hug content height where appropriate; fixed height requires a deliberate clipping/overflow decision.
- Avoid per-child position nudges to compensate for incorrect container sizing. Verify narrow and wide representative sizes for wrapping, clipping and stable alignment.

## Reusable design system
- Inspect existing components, collections, modes, variable values and bindings first.
- Create semantic foundation variables, then reusable component masters, bind applicable properties to variables and compose screens from instances. Keep stable identities and reuse existing tokens/components.
- Record component roles, states, variants, and chosen theme modes here. Verify that mode changes resolve the intended bound values.

## Images and vectors
- Reuse supplied project assets. Offer generated imagery or SVG artwork when it materially improves the requested design and the brief leaves it open; ask about intent before preparing a generation request.
- Generation preparation opens the existing composer for review. It does not submit a paid request or promise an unavailable model.

## Acceptance checks
- Save complete, valid source documents and inspect diagnostics.
- Verify screenshots of changed frames at representative sizes; fix misalignment, overlaps, clipping, typography and contrast before reporting completion.
- Check component reuse and bound variable modes. Preserve user content and existing project rules.
"#;

/// Project-local declarations consumed by TypeScript-compatible editor
/// tooling when an `.fnx` source is open.
pub(crate) const FNX_TYPES_NAME: &str = "fnx.d.ts";

pub(crate) const FNX_TYPES: &str = include_str!("fnx.d.ts");

pub(crate) const FNX_PRETTIER_NAME: &str = ".prettierrc.json";
pub(crate) const FNX_PRETTIER: &str = include_str!("fnx.prettierrc.json");

/// The seed contents of [`AGENTS_MD_NAME`]. Written only when absent so a
/// user's edits are never clobbered; untouched previous seeds are upgraded.
/// The guide is intentionally practical and format-accurate — it is derived
/// from the real FNX projection (spec 0015), not invented.
pub(crate) const AGENTS_MD: &str = r##"# Working on this Fanta design project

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
"##;

/// `fanta.json` — the root manifest of a project directory.
///
/// Mirrors the `.fant` [`crate::Manifest`] in spirit (schema version, doc id,
/// app version, timestamps) but for the unzipped, git-native tree. Binary
/// integrity metadata lives in `assets/index.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectManifest {
    /// Always [`FORMAT_TAG`]. The presence of this tag is what
    /// [`is_project_dir`] checks.
    pub format: String,
    /// Project *layout* version ([`PROJECT_VERSION`]) — bumped when the
    /// directory shape changes, independently of the doc schema.
    pub version: u32,
    /// [`fanta_doc::DocId`] of the project's document, in display form
    /// (`d_<ULID>`).
    pub project_id: String,
    /// Doc schema version of the projected JSON, gating migrations on read.
    pub schema_version: u32,
    /// Fantaisa build that wrote the tree. Diagnostic only.
    pub app_version: String,
    /// Unix epoch seconds. Sourced from the doc's own metadata (not the wall
    /// clock) so identical input docs project to byte-identical trees.
    pub created_at: i64,
    // Deliberately NO `modified_at`. Nothing reads one here — the doc's own
    // `doc/metadata.json` carries the authoritative timestamp (and the 3-way
    // merge tie-breaks on it) — so a copy in this file would only churn the
    // project's identity file on every save, putting a fourth file in a diff
    // that a one-node edit should keep to two. Git already records when the
    // tree changed. Older trees still carry the field; serde ignores it.
    /// How designs are stored: absent for FNX source, the only storage a save
    /// writes (spec 0015 R10); [`STORAGE_WEB`] in a project saved as plain
    /// web files (spec 0007), which still opens and converts on its next
    /// save, and in a web export.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage: Option<String>,
}

/// [`ProjectManifest::storage`] value of the plain-web-files format.
pub const STORAGE_WEB: &str = "web";

impl ProjectManifest {
    /// Manifest for an existing doc. `created_at` comes from `doc.metadata` so
    /// the projection is a pure function of the doc.
    pub fn for_doc(doc: &Doc) -> Self {
        Self {
            format: FORMAT_TAG.to_owned(),
            version: PROJECT_VERSION,
            project_id: doc.id.to_string(),
            schema_version: doc.schema_version,
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
            created_at: doc.metadata.created_at,
            storage: None,
        }
    }

    /// Manifest for a brand-new, empty project (used by
    /// [`scaffold_project_tree`]). Mints a fresh [`DocId`] and stamps the
    /// current time.
    pub fn new_empty() -> Self {
        Self {
            format: FORMAT_TAG.to_owned(),
            version: PROJECT_VERSION,
            project_id: DocId::new().to_string(),
            schema_version: SCHEMA_VERSION,
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
            created_at: unix_seconds_now(),
            storage: None,
        }
    }
}

/// Create the skeleton of an empty project at `dir`: the standard directories,
/// a `.gitignore`, and a fresh [`ProjectManifest`]. No git operations — repo
/// init is the app layer's job (spec 09 §A.1).
#[cfg(feature = "native")]
pub fn scaffold_project_tree(dir: &Path) -> Result<()> {
    let existing_manifest = dir.join(FANTA_JSON).exists();
    if existing_manifest {
        read_manifest(dir)?;
    }
    scaffold_project_directories(dir)?;
    seed_gitignore(dir)?;
    seed_agents_md(dir)?;
    seed_fanta_spec(dir)?;
    seed_fnx_types(dir)?;
    seed_fnx_prettier(dir)?;
    if !existing_manifest {
        write_json_file(
            &dir.join(FANTA_JSON),
            &serde_json::to_value(ProjectManifest::new_empty())?,
        )?;
    }
    Ok(())
}

#[cfg(feature = "native")]
pub(super) fn scaffold_project_directories(dir: &Path) -> Result<()> {
    fs::create_dir_all(dir.join(DOC_DIR))?;
    fs::create_dir_all(dir.join(PAGES_DIR))?;
    fs::create_dir_all(dir.join(COMPONENTS_DIR))?;
    for media in super::media::MEDIA_DIRS {
        fs::create_dir_all(dir.join(ASSETS_DIR).join(media))?;
    }
    fs::create_dir_all(dir.join(PREVIEWS_DIR))?;
    fs::create_dir_all(dir.join(EXPORTS_DIR))?;
    Ok(())
}

#[cfg(feature = "native")]
pub(super) fn fresh_project_editor_support() -> [(&'static str, &'static [u8]); 6] {
    [
        (GITIGNORE_NAME, GITIGNORE.as_bytes()),
        (AGENTS_MD_NAME, AGENTS_MD.as_bytes()),
        ("fanta.md", FANTA_SPEC.as_bytes()),
        (FNX_TYPES_NAME, FNX_TYPES.as_bytes()),
        (FNX_PRETTIER_NAME, FNX_PRETTIER.as_bytes()),
        (PRETTIERIGNORE_NAME, PRETTIERIGNORE.as_bytes()),
    ]
}

/// Seed editor support files that are missing from an existing project.
///
/// This validates the project manifest, then creates only the project-local
/// FNX declarations and default Prettier configuration. Support files someone
/// edited, custom Prettier configurations, the manifest, and all design files
/// are left untouched.
#[cfg(feature = "native")]
pub fn ensure_project_editor_support(dir: &Path) -> Result<()> {
    read_manifest(dir)?;
    seed_gitignore(dir)?;
    seed_fnx_types(dir)?;
    seed_fnx_prettier(dir)?;
    seed_prettierignore(dir)?;
    // The agent guide is editor support too: it is the de-facto language spec
    // an AI agent reads before touching `.fnx`. Previously only snapshot
    // imports seeded it, so projects written by `write_project_tree` never
    // gained the guide at all.
    seed_agents_md(dir)?;
    seed_fanta_spec(dir)
}

#[cfg(feature = "native")]
fn seed_fanta_spec(dir: &Path) -> Result<()> {
    let path = dir.join("fanta.md");
    if path.exists() {
        return Ok(());
    }
    super::write::write_with_parents(&path, FANTA_SPEC.as_bytes())
}

#[cfg(feature = "native")]
fn seed_gitignore(dir: &Path) -> Result<()> {
    let path = dir.join(GITIGNORE_NAME);
    match fs::read(&path) {
        Ok(existing) if existing == b"previews/\nexports/\n.DS_Store\n" => {
            super::write::write_with_parents(&path, GITIGNORE.as_bytes())?;
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            super::write::write_with_parents(&path, GITIGNORE.as_bytes())?;
        }
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Write the [`AGENTS_MD`] guide to the project root, but only when no
/// customized `AGENTS.md` already exists. The exact previous seed is upgraded
/// so corrected agent instructions reach existing projects; customizations
/// survive re-saves.
#[cfg(feature = "native")]
fn seed_agents_md(dir: &Path) -> Result<()> {
    let path = dir.join(AGENTS_MD_NAME);
    // Upgrade only the exact previous seed; edited guides remain user-owned.
    let previous_seeds = [
        "7d239070095503e6e0fbbe308376d50d5e75043e7f86041addcf69288ec0c340",
        "9b50be64e96b0a3a0dae85e78f5855821edf2969ce4ea74de0cbc8f0035a716a",
        "e9cd2913d2c9f6cb86653928d192fa1a11668fc0e9feffed2f2c2b760f4565e7",
        "057778f31c69d024845123c01ee02d5a91d0736e2743806b47234cc99670007d",
        "71d49782238e8e17464761de73b4b71a807e1d9346582a1c00e38f00e7993065",
        "b95dd139e72304af8d38947f10b594bb70c455db8c75f2332ff45b33423ec756",
        "cb02692ceaa70322e52d03b14a2b7ffa029ebce479f3216645b45eb65a1d52b3",
        "e8d497228bc1bd876e263bef5320438ca39e57520ec240398c8ee5760d152026",
        "43f0a9f47c7fdc11a6cb38db65958a57cb38a4f4f7a04387a8132abe42dd867d",
        "e5892602bc4798dcb3858af3ad520b8674aa3b1c1d49bdf64479638b34d757ff",
        "43353800872700d6036aaca86de4fe187726e5f2c310e6bfc4850e6d9dc706ea",
        "e2776a06cc244df4497fe647fe67a2bf1fa7e8847fad1ca03deb9215b732feef",
        "ca64d6dd9ae515900b9decd873946b056748f2d92b036c03da83eda48121c91d",
        "0d17e896cf1a36e84bde9b99ba19cc8a2019411125d65d7ace18cc1cfcb599ac",
        "48f1fec5c51a5c1422f5dfc4e7f69b54c9ae96db929fba1e1a1326d723e9837e",
    ];
    seed_or_upgrade(&path, AGENTS_MD, &previous_seeds)
}

#[cfg(feature = "native")]
fn seed_or_upgrade(path: &Path, current: &str, previous_seeds: &[&str]) -> Result<()> {
    let should_write = match fs::read(path) {
        Ok(contents) => {
            // Git on Windows checks the file out with CRLF line endings.
            let contents = String::from_utf8_lossy(&contents).replace("\r\n", "\n");
            previous_seeds.contains(&format!("{:x}", Sha256::digest(contents)).as_str())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
        Err(error) => return Err(error.into()),
    };
    if should_write {
        super::write::write_with_parents(path, current.as_bytes())?;
    }
    Ok(())
}

#[cfg(feature = "native")]
fn seed_fnx_types(dir: &Path) -> Result<()> {
    // An older seed calls `background="#FFFFFF"` a type error.
    let previous_seeds = [
        "15d99768af8247edfe5588e1d2003e74beabb0349c812488adfcfce2ef9c1504",
        "0b72f55e43a2015f5f52d2b73aa0f4086e6b247b573c7c804e509f673a54e67f",
        "a27086f2d7da1502ca40b63682a2e9e0fee04726e53cb712643612766698ee50",
        "090ad05aeb94c7f2d286acc70de899dd11b08cae6a93b8dbc2680d24a8882a00",
        "f8aedb9e6330b2d881f773e5117a0fb71cbcdadd2ff98b88d0de9e7139088641",
        "662bd1d06daf68d12b6c2bdc93d3c907c6f3f87969b04edb87b4257cde53dd8a",
        "b1b8ce183096e633c3f89daed89a9023cc92d928a4189e5ad582f86d7e402146",
        "89ea992d6853d0689adcf1b539d7af1fabaf1fbdced8ad72c0685b288b29d058",
        "85f6941db05622c1d17c704a9fe5976313702e441fedf1c85866751e1fcc73b1",
        "7dd4246606760e4c07abed01f8d19c5eb83211b97813bcfc5331005b0634eac8",
        "20805870161e0297bb3450ae521ad56723bd5a2d492ffe7954db0448d4fb4dd5",
    ];
    seed_or_upgrade(&dir.join(FNX_TYPES_NAME), FNX_TYPES, &previous_seeds)
}

/// The engine's printer is the one canonical formatter for `.fnx`: it emits
/// deterministic bytes, and the sidecar/mirror machinery patches that exact
/// text surgically. A host formatter (prettier, editor format-on-save)
/// rewriting generated source creates two competing canonical forms — every
/// open and save then rewrites the whole file, each side sees a foreign edit,
/// and change detection degenerates. Seed a `.prettierignore` so tooling that
/// honors it leaves `.fnx` alone; the `.prettierrc.json` overrides remain for
/// a user who deliberately deletes the ignore.
const PRETTIERIGNORE_NAME: &str = ".prettierignore";
const PRETTIERIGNORE: &str = "# Generated Fanta design source: the engine printer is its canonical
# formatter; reformatting it fights the surgical source patcher.
*.fnx
";

#[cfg(feature = "native")]
fn seed_prettierignore(dir: &Path) -> Result<()> {
    let path = dir.join(PRETTIERIGNORE_NAME);
    if !path.exists() {
        super::write::write_with_parents(&path, PRETTIERIGNORE.as_bytes())?;
    }
    Ok(())
}

#[cfg(feature = "native")]
fn seed_fnx_prettier(dir: &Path) -> Result<()> {
    let existing_config = [
        ".prettierrc",
        ".prettierrc.json",
        ".prettierrc.json5",
        ".prettierrc.yml",
        ".prettierrc.yaml",
        ".prettierrc.js",
        ".prettierrc.cjs",
        ".prettierrc.mjs",
        "prettier.config.js",
        "prettier.config.cjs",
        "prettier.config.mjs",
        "prettier.config.ts",
        "prettier.config.cts",
        "prettier.config.mts",
    ]
    .into_iter()
    .any(|name| dir.join(name).exists());
    if !existing_config {
        super::write::write_with_parents(&dir.join(FNX_PRETTIER_NAME), FNX_PRETTIER.as_bytes())?;
    }
    Ok(())
}

/// Whether `dir` looks like a Fantaisa project: a `fanta.json` exists, parses
/// as JSON, and carries the [`FORMAT_TAG`]. Never errors — any failure is
/// simply "not a project".
pub fn is_project_dir(dir: &Path) -> bool {
    let Ok(text) = fs::read_to_string(dir.join(FANTA_JSON)) else {
        return false;
    };
    serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| v.get("format").and_then(Value::as_str).map(String::from))
        .is_some_and(|tag| tag == FORMAT_TAG)
}

/// Read and validate `fanta.json`. A missing, unreadable, or untagged manifest
/// is [`FormatError::NotAProject`]; a newer layout version is
/// [`FormatError::UnsupportedProjectVersion`].
pub(crate) fn read_manifest(dir: &Path) -> Result<ProjectManifest> {
    read_manifest_with_source(dir).map(|(manifest, _)| manifest)
}

pub(crate) fn read_manifest_with_source(dir: &Path) -> Result<(ProjectManifest, String)> {
    read_manifest_with_source_in(&super::tree_source::TreeSource::Dir, dir)
}

pub(crate) fn read_manifest_with_source_in(
    source: &super::tree_source::TreeSource<'_>,
    dir: &Path,
) -> Result<(ProjectManifest, String)> {
    // Transaction recovery is disk-concurrency machinery; a memory map is a
    // caller-owned snapshot with nothing to recover.
    if matches!(source, super::tree_source::TreeSource::Dir) {
        super::write::recover_project_transaction(dir)?;
    }
    let not_a_project = || FormatError::NotAProject {
        path: dir.to_path_buf(),
    };
    let text = source
        .read_to_string(&dir.join(FANTA_JSON))
        .map_err(|_| not_a_project())?;
    let manifest: ProjectManifest = serde_json::from_str(&text).map_err(|_| not_a_project())?;
    if manifest.format != FORMAT_TAG {
        return Err(not_a_project());
    }
    if manifest.version > PROJECT_VERSION {
        return Err(FormatError::UnsupportedProjectVersion {
            found: manifest.version,
            supported: PROJECT_VERSION,
        });
    }
    Ok((manifest, text))
}

/// The canonical byte form of a projected JSON file: pretty-printed with a
/// trailing newline. Pretty + newline keeps the files diff- and `cat`-friendly
/// and is part of the byte-determinism contract; every JSON file the writer
/// projects goes through this one function.
pub(crate) fn json_bytes(value: &Value) -> Result<Vec<u8>> {
    // The full app enables `preserve_order`; standalone format tools may not.
    let mut value = value.clone();
    value.sort_all_objects();
    let mut text = serde_json::to_string_pretty(&value)?;
    text.push('\n');
    Ok(text.into_bytes())
}

/// Write `value` in the [`json_bytes`] form, creating parent directories.
#[cfg(feature = "native")]
pub(crate) fn write_json_file(path: &Path, value: &Value) -> Result<()> {
    super::write::write_with_parents(path, &json_bytes(value)?)
}

/// Read a JSON file. A missing file maps to [`FormatError::MissingFile`] with
/// the full path so the error names the culprit.
pub(crate) fn read_json_file(path: &Path) -> Result<Value> {
    read_json_file_in(&super::tree_source::TreeSource::Dir, path)
}

pub(crate) fn read_json_file_in(
    source: &super::tree_source::TreeSource<'_>,
    path: &Path,
) -> Result<Value> {
    let text = source.read_to_string(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            FormatError::MissingFile {
                name: path.display().to_string(),
            }
        } else {
            FormatError::Io(e)
        }
    })?;
    serde_json::from_str(&text)
        .map_err(|error| FormatError::InvalidProjectTree(format!("{}: {error}", path.display())))
}

/// Read a JSON file, substituting `fallback` when the file doesn't exist.
/// Used for the doc singletons whose absence means "default".
pub(crate) fn read_json_or(path: &Path, fallback: Value) -> Result<Value> {
    if path.exists() {
        read_json_file(path)
    } else {
        Ok(fallback)
    }
}

/// Longest slug [`slugify`] produces. Long enough for real page names, short
/// enough that nested project paths stay comfortably under OS path limits.
pub(crate) const MAX_SLUG_LEN: usize = 48;

/// Project a design name onto a directory-safe slug: lowercase, ASCII
/// alphanumerics kept, every other run of characters collapsed to a single
/// `-`, trimmed at both ends, capped at [`MAX_SLUG_LEN`]. A name with nothing
/// usable (empty, all emoji, …) becomes `fallback`.
pub fn slugify(name: &str, fallback: &str) -> String {
    let mut slug = String::new();
    let mut pending_separator = false;
    for character in name.chars() {
        if character.is_ascii_alphanumeric() {
            if pending_separator && !slug.is_empty() {
                slug.push('-');
            }
            pending_separator = false;
            slug.push(character.to_ascii_lowercase());
        } else {
            pending_separator = true;
        }
    }
    slug.truncate(MAX_SLUG_LEN);
    while slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() {
        fallback.to_owned()
    } else {
        slug
    }
}

/// The serde JSON form of an id — the bare 26-char ULID string (ids serialize
/// `#[serde(transparent)]`, without the `n_`/`c_` display prefix). This is the
/// key shape used inside `scene.nodes` and the component maps, as opposed to
/// the prefixed `Display` form used for file and directory names.
pub(crate) fn json_key<T: Serialize>(id: &T) -> Result<String> {
    match serde_json::to_value(id)? {
        Value::String(s) => Ok(s),
        other => Err(FormatError::InvalidProjectTree(format!(
            "id did not serialize to a string: {other}"
        ))),
    }
}

/// Inverse of [`json_key`]: parse a bare ULID map key back into a typed id.
pub(crate) fn id_from_key<T: serde::de::DeserializeOwned>(key: &str) -> Result<T> {
    serde_json::from_value(Value::String(key.to_owned()))
        .map_err(|e| FormatError::InvalidProjectTree(format!("invalid id key {key:?}: {e}")))
}

/// Directory entries sorted by path — deterministic iteration for readers.
pub(crate) fn sorted_entries(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir)? {
        out.push(entry?.path());
    }
    out.sort();
    Ok(out)
}

fn unix_seconds_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn projected_json_is_identical_across_insertion_orders() {
        let unsorted: Value = serde_json::from_str(
            r#"{"z":[{"z":9,"a":"$Colors/Accent"},null,3,false],"a":{"z":21.762165069580078,"a":"literal reference"}}"#,
        )
        .expect("unsorted metadata");
        let sorted: Value = serde_json::from_str(
            r#"{"a":{"a":"literal reference","z":21.762165069580078},"z":[{"a":"$Colors/Accent","z":9},null,3,false]}"#,
        )
        .expect("sorted metadata");
        let original = serde_json::to_string(&unsorted).expect("original metadata");
        let expected = br#"{
  "a": {
    "a": "literal reference",
    "z": 21.762165069580078
  },
  "z": [
    {
      "a": "$Colors/Accent",
      "z": 9
    },
    null,
    3,
    false
  ]
}
"#;
        let bytes = json_bytes(&unsorted).expect("projected metadata");
        assert_eq!(bytes.as_slice(), expected);
        assert_eq!(json_bytes(&sorted).expect("reordered metadata"), bytes);
        assert_eq!(
            serde_json::from_slice::<Value>(&bytes).expect("reloaded metadata"),
            unsorted
        );
        assert_eq!(
            serde_json::to_string(&unsorted).expect("metadata after projection"),
            original,
            "projection must not reorder the caller's opaque metadata"
        );
    }

    #[test]
    fn scaffold_creates_skeleton_and_manifest() {
        let dir = tempdir().unwrap();
        scaffold_project_tree(dir.path()).unwrap();
        for sub in [
            DOC_DIR,
            PAGES_DIR,
            COMPONENTS_DIR,
            PREVIEWS_DIR,
            EXPORTS_DIR,
        ] {
            assert!(dir.path().join(sub).is_dir(), "missing {sub}");
        }
        for media in super::super::media::MEDIA_DIRS {
            assert!(dir.path().join(ASSETS_DIR).join(media).is_dir());
        }
        assert_eq!(
            fs::read_to_string(dir.path().join(GITIGNORE_NAME)).unwrap(),
            GITIGNORE
        );
        let manifest = read_manifest(dir.path()).unwrap();
        assert_eq!(manifest.format, FORMAT_TAG);
        assert_eq!(manifest.version, PROJECT_VERSION);
        assert_eq!(manifest.schema_version, fanta_doc::SCHEMA_VERSION);
        assert!(manifest.project_id.starts_with("d_"));
    }

    #[test]
    fn scaffolding_an_existing_project_preserves_its_manifest_and_custom_ignore() {
        let dir = tempdir().expect("project directory");
        scaffold_project_tree(dir.path()).expect("initial scaffold");
        let manifest = fs::read(dir.path().join(FANTA_JSON)).expect("initial manifest");
        fs::write(
            dir.path().join(GITIGNORE_NAME),
            b"# project-specific rules\n",
        )
        .expect("custom ignore");

        scaffold_project_tree(dir.path()).expect("repeat scaffold");

        assert_eq!(
            fs::read(dir.path().join(FANTA_JSON)).expect("manifest"),
            manifest
        );
        assert_eq!(
            fs::read(dir.path().join(GITIGNORE_NAME)).expect("custom ignore"),
            b"# project-specific rules\n"
        );
    }

    #[test]
    fn project_design_spec_is_seeded_and_customizations_are_preserved() -> Result<()> {
        let dir = tempdir()?;
        scaffold_project_tree(dir.path())?;
        assert_eq!(fs::read_to_string(dir.path().join("fanta.md"))?, FANTA_SPEC);
        fs::write(
            dir.path().join("fanta.md"),
            "# Custom brand\nUse indigo buttons.",
        )?;
        ensure_project_editor_support(dir.path())?;
        scaffold_project_tree(dir.path())?;
        assert_eq!(
            fs::read_to_string(dir.path().join("fanta.md"))?,
            "# Custom brand\nUse indigo buttons."
        );
        Ok(())
    }

    /// A project written before the manifest dropped its per-save timestamp
    /// still opens: the field is simply ignored, and the manifest is rewritten
    /// without it the next time the projection touches it.
    #[test]
    fn manifest_from_an_older_build_still_opens() {
        let dir = tempdir().unwrap();
        scaffold_project_tree(dir.path()).unwrap();
        let mut value: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(dir.path().join(FANTA_JSON)).unwrap())
                .unwrap();
        value
            .as_object_mut()
            .expect("manifest is a JSON object")
            .insert("modified_at".to_owned(), serde_json::json!(1_700_000_002));
        write_json_file(&dir.path().join(FANTA_JSON), &value).unwrap();

        let manifest = read_manifest(dir.path()).unwrap();
        assert_eq!(manifest.format, FORMAT_TAG);
        assert_eq!(manifest.version, PROJECT_VERSION);
    }

    #[test]
    fn scaffold_seeds_agents_md_but_never_overwrites_a_user_copy() {
        // A fresh project gets the AGENTS.md guide, recognizable by its marker.
        let fresh = tempdir().unwrap();
        scaffold_project_tree(fresh.path()).unwrap();
        let seeded = fs::read_to_string(fresh.path().join(AGENTS_MD_NAME)).unwrap();
        assert!(
            seeded.contains("# Working on this Fanta design project"),
            "seeded AGENTS.md is missing its marker heading"
        );
        assert_eq!(seeded, AGENTS_MD, "fresh scaffold writes the template seed");

        // A pre-existing AGENTS.md is a user document — scaffolding must leave
        // it byte-for-byte intact (this covers re-saves of an existing project,
        // whose save path scaffolds before writing).
        let customized = tempdir().unwrap();
        let custom = "# My own notes\n\nDon't touch this.\n";
        fs::write(customized.path().join(AGENTS_MD_NAME), custom).unwrap();
        scaffold_project_tree(customized.path()).unwrap();
        assert_eq!(
            fs::read_to_string(customized.path().join(AGENTS_MD_NAME)).unwrap(),
            custom,
            "an existing AGENTS.md must be preserved"
        );
    }

    /// A project still holding a guide Fanta seeded gets the current one,
    /// whichever line endings git checked it out with.
    fn assert_seed_is_upgraded(previous: &str) {
        let unix = previous.replace("\r\n", "\n");
        for seed in [unix.replace('\n', "\r\n"), unix] {
            let project = tempdir().unwrap();
            fs::write(project.path().join(AGENTS_MD_NAME), seed).unwrap();
            scaffold_project_tree(project.path()).unwrap();
            assert_eq!(
                fs::read_to_string(project.path().join(AGENTS_MD_NAME)).unwrap(),
                AGENTS_MD,
                "the previous seed's hash is missing from `previous_seeds`"
            );
        }
    }

    #[test]
    fn the_guide_seeded_before_the_repair_section_is_upgraded() {
        assert_seed_is_upgraded(include_str!(
            "../../tests/guides/before-the-repair-section.md"
        ));
    }

    #[test]
    fn the_guide_without_nested_text_is_upgraded() {
        assert_seed_is_upgraded(include_str!("../../tests/guides/before-nested-text.md"));
    }

    #[test]
    fn the_guide_that_sent_agents_to_the_snapshot_store_is_upgraded() {
        let previous = include_str!("../../tests/guides/snapshot-store-repair.md");
        assert!(previous.contains("--git-dir"));
        assert_seed_is_upgraded(previous);
    }

    /// Spec 0015 R16: a project seeded while designs were stored as web files
    /// gets the FNX guide on its next save.
    #[test]
    fn the_guide_that_described_web_storage_is_upgraded() {
        let previous = include_str!("../../tests/guides/web-storage.md");
        assert!(previous.contains("Opening `index.html` in any browser"));
        assert_seed_is_upgraded(previous);
    }

    #[test]
    fn scaffold_seeds_fnx_types_but_preserves_project_extensions() {
        let project = tempdir().unwrap();
        scaffold_project_tree(project.path()).unwrap();
        assert!(FNX_TYPES.contains("type FnxFill ="));
        assert!(FNX_TYPES.contains("interface FnxTextStyle"));
        assert!(FNX_TYPES.contains("interface FnxPathData"));
        assert!(FNX_TYPES.contains("export function Text"));
        assert_eq!(
            fs::read_to_string(project.path().join(FNX_TYPES_NAME)).unwrap(),
            FNX_TYPES
        );

        let previous = include_str!("../../tests/guides/before-plain-attributes.d.ts");
        fs::write(project.path().join(FNX_TYPES_NAME), previous).unwrap();
        scaffold_project_tree(project.path()).unwrap();
        assert_eq!(
            fs::read_to_string(project.path().join(FNX_TYPES_NAME)).unwrap(),
            FNX_TYPES,
            "the previous types' hash is missing from `previous_seeds`"
        );

        let custom = format!("{FNX_TYPES}\ninterface ProjectTokens {{ brand: FnxColor }}\n");
        fs::write(project.path().join(FNX_TYPES_NAME), &custom).unwrap();
        scaffold_project_tree(project.path()).unwrap();
        assert_eq!(
            fs::read_to_string(project.path().join(FNX_TYPES_NAME)).unwrap(),
            custom
        );
    }

    #[test]
    fn scaffold_seeds_fnx_prettier_defaults_without_overriding_user_config() {
        let project = tempdir().unwrap();
        scaffold_project_tree(project.path()).unwrap();
        assert_eq!(
            fs::read_to_string(project.path().join(FNX_PRETTIER_NAME)).unwrap(),
            FNX_PRETTIER
        );

        let custom_project = tempdir().unwrap();
        let custom = "export default { singleQuote: true };\n";
        fs::write(custom_project.path().join("prettier.config.mjs"), custom).unwrap();
        scaffold_project_tree(custom_project.path()).unwrap();
        assert!(!custom_project.path().join(FNX_PRETTIER_NAME).exists());
        assert_eq!(
            fs::read_to_string(custom_project.path().join("prettier.config.mjs")).unwrap(),
            custom
        );
    }

    #[test]
    fn editor_support_can_be_seeded_without_touching_project_data() {
        let project = tempdir().unwrap();
        scaffold_project_tree(project.path()).unwrap();
        fs::remove_file(project.path().join(FNX_TYPES_NAME)).unwrap();
        fs::remove_file(project.path().join(FNX_PRETTIER_NAME)).unwrap();

        let design_dir = project.path().join(PAGES_DIR).join("existing-page");
        fs::create_dir_all(&design_dir).unwrap();
        let design_path = design_dir.join(PAGE_FNX);
        let design = b"// existing design bytes\n<Frame name=\"Keep me\" />\n";
        fs::write(&design_path, design).unwrap();
        let manifest_before = fs::read(project.path().join(FANTA_JSON)).unwrap();

        ensure_project_editor_support(project.path()).unwrap();

        assert_eq!(
            fs::read(project.path().join(FANTA_JSON)).unwrap(),
            manifest_before
        );
        assert_eq!(fs::read(design_path).unwrap(), design);
        assert_eq!(
            fs::read_to_string(project.path().join(FNX_TYPES_NAME)).unwrap(),
            FNX_TYPES
        );
        assert_eq!(
            fs::read_to_string(project.path().join(FNX_PRETTIER_NAME)).unwrap(),
            FNX_PRETTIER
        );
    }

    #[test]
    fn editor_support_preserves_custom_types_and_prettier_configuration() {
        let project = tempdir().unwrap();
        scaffold_project_tree(project.path()).unwrap();
        fs::remove_file(project.path().join(FNX_PRETTIER_NAME)).unwrap();
        let custom_types = "export {};\ndeclare global { interface ProjectOnly {} }\n";
        let custom_prettier = "export default { printWidth: 72 };\n";
        fs::write(project.path().join(FNX_TYPES_NAME), custom_types).unwrap();
        fs::write(project.path().join("prettier.config.mjs"), custom_prettier).unwrap();

        ensure_project_editor_support(project.path()).unwrap();
        ensure_project_editor_support(project.path()).unwrap();

        assert_eq!(
            fs::read_to_string(project.path().join(FNX_TYPES_NAME)).unwrap(),
            custom_types
        );
        assert_eq!(
            fs::read_to_string(project.path().join("prettier.config.mjs")).unwrap(),
            custom_prettier
        );
        assert!(!project.path().join(FNX_PRETTIER_NAME).exists());
    }

    #[test]
    fn editor_support_rejects_non_projects_without_writing_files() {
        let directory = tempdir().unwrap();
        let error = ensure_project_editor_support(directory.path()).unwrap_err();
        assert!(matches!(error, FormatError::NotAProject { .. }));
        assert!(fs::read_dir(directory.path()).unwrap().next().is_none());
    }

    #[test]
    fn is_project_dir_true_after_scaffold_false_otherwise() {
        let project = tempdir().unwrap();
        scaffold_project_tree(project.path()).unwrap();
        assert!(is_project_dir(project.path()));

        let empty = tempdir().unwrap();
        assert!(!is_project_dir(empty.path()));

        // A fanta.json with the wrong format tag is not a project.
        let wrong = tempdir().unwrap();
        fs::write(wrong.path().join(FANTA_JSON), r#"{"format":"zip"}"#).unwrap();
        assert!(!is_project_dir(wrong.path()));

        // Garbled JSON is not a project either.
        let garbled = tempdir().unwrap();
        fs::write(garbled.path().join(FANTA_JSON), "{nope").unwrap();
        assert!(!is_project_dir(garbled.path()));
    }

    #[test]
    fn newer_project_version_is_rejected() {
        let dir = tempdir().unwrap();
        scaffold_project_tree(dir.path()).unwrap();
        let mut v: Value =
            serde_json::from_str(&fs::read_to_string(dir.path().join(FANTA_JSON)).unwrap())
                .unwrap();
        v["version"] = Value::from(PROJECT_VERSION + 1);
        write_json_file(&dir.path().join(FANTA_JSON), &v).unwrap();
        let err = read_manifest(dir.path()).unwrap_err();
        assert!(matches!(
            err,
            FormatError::UnsupportedProjectVersion { found, supported }
                if found == PROJECT_VERSION + 1 && supported == PROJECT_VERSION
        ));
    }

    #[test]
    fn slugify_keeps_ascii_alphanumerics_and_collapses_the_rest() {
        assert_eq!(slugify("Page 1", "page"), "page-1");
        assert_eq!(slugify("Home Screen", "page"), "home-screen");
        assert_eq!(slugify("  --  Hello,   World!  ", "page"), "hello-world");
        assert_eq!(slugify("UPPER lower 42", "page"), "upper-lower-42");
    }

    #[test]
    fn slugify_drops_non_ascii_and_emoji() {
        assert_eq!(slugify("Página Café", "page"), "p-gina-caf");
        assert_eq!(slugify("☕ Break ☕", "page"), "break");
        assert_eq!(slugify("日本語", "page"), "page");
        assert_eq!(slugify("🎨🎨🎨", "component"), "component");
    }

    #[test]
    fn slugify_empty_and_symbol_only_names_use_the_fallback() {
        assert_eq!(slugify("", "page"), "page");
        assert_eq!(slugify("   ", "page"), "page");
        assert_eq!(slugify("!!!///???", "component"), "component");
    }

    #[test]
    fn slugify_caps_length_without_a_trailing_dash() {
        let long = "a".repeat(80);
        assert_eq!(slugify(&long, "page"), "a".repeat(MAX_SLUG_LEN));
        // Truncation landing on a separator must not leave a trailing dash.
        let boundary = format!("{} {}", "a".repeat(MAX_SLUG_LEN - 1), "b".repeat(20));
        let slug = slugify(&boundary, "page");
        assert_eq!(slug, "a".repeat(MAX_SLUG_LEN - 1));
        assert!(!slug.ends_with('-'));
        assert!(slug.len() <= MAX_SLUG_LEN);
    }

    #[test]
    fn slugify_is_deterministic() {
        for name in ["Page 1", "Página Café", "🎨", ""] {
            assert_eq!(slugify(name, "page"), slugify(name, "page"));
        }
    }

    #[test]
    fn json_key_is_bare_ulid_and_round_trips() {
        let id = fanta_doc::NodeId::new();
        let key = json_key(&id).unwrap();
        assert_eq!(key.len(), 26, "bare ULID, no prefix");
        assert_eq!(id.to_string(), format!("n_{key}"));
        let back: fanta_doc::NodeId = id_from_key(&key).unwrap();
        assert_eq!(back, id);
    }
}
