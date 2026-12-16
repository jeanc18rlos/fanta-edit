# Fanta project files

A Fanta project is a directory with a `fanta.json` manifest. Its files are the
persisted design: FNX source for each page and component master, and JSON
(ADR 0032, spec 0015). The canvas holds a parsed editing and rendering cache.
Saving a canvas change writes the changed files; an external editor or branch
switch enters through the same file reconciliation path. The web files (SVG,
CSS, HTML and a browser viewer) are an export written outside the project
([Web export](#web-export)).

## Layout and ownership

| Path | Meaning | Edit by hand? |
| --- | --- | --- |
| `fanta.json` | Project ID and schema/layout versions | No |
| `AGENTS.md`, `fanta.md` | The agent guide and the project's design specification, seeded when missing | Yes — once changed they are yours; an untouched guide is upgraded |
| `fnx.d.ts`, `.prettierrc.json`, `.prettierignore` | FNX types for editor tooling, and formatter settings that keep formatters away from `.fnx` | Yes |
| `.fanta/` | Fanta's private state: `history.git` holds the snapshots taken around saves. Ignores itself for git | No — never edit, and never run `git` against it; delete it to drop the snapshots |
| `pages/<slug>/page.json` | Page ID, name, and order | Change name/order with care; keep the ID |
| `pages/<slug>/page.fss`, `components/<slug>/master.fss` | The styles of a design's layers, one rule per layer name, beside its FNX source. Absent when it has none | Yes — as the `.fnx` |
| `pages/<slug>/page.fnx` | One page's node tree | Yes — see [the hand-edit contract](#fnx-source-and-the-hand-edit-contract) |
| `pages/<slug>/page.ids.json` | Id and sibling-order sidecar | No — the editor keeps it in sync, and the load rebuilds a missing or damaged one from the ids in the source |
| `components/<slug>/def.json` | Component identity and definition | Keep IDs and root consistent |
| `components/<slug>/master.fnx` + `master.ids.json` | One component master's tree and its sidecar | As for a page: the `.fnx` yes, the sidecar no |
| `components/<set>/set.json`, `components/<set>/<variant>/` | A variant set's axes, values and default, and one folder per variant | No — use the editor's variant ops |
| `doc/variables.json`, `doc/active_modes.json` | Tokens (`color`, `float`, `string`, `boolean`, `typography`, `enum` with its `options`, `image` asset ids) and current modes | Yes, as valid JSON |
| `doc/metadata.json`, `doc/motion.json`, `doc/flow_start.json`, `doc/styles.json` | Project metadata, animation, prototype start, shared styles | Yes, as valid JSON |
| `doc/asset_library.json` | Names and kinds of the project's media; an entry linked by path carries `"path"` | Rebuilt from the sources for linked media |
| `assets/<family>/<AssetId>.<ext>` | Media the editor and the importers add | Add through an importer when possible |
| `assets/index.json` | Full SHA-256 digest and size for each managed asset | Update together with any binary file |
| `fonts/` | Font files the project uses (`.ttf`, `.otf`, `.ttc`, `.otc`), registered when the project opens | Yes — never written or pruned by a save |
| Any other folder, such as `images/` | Media a design links by its path | Yes — a save never writes or removes a linked file |
| `previews/`, `exports/` | Derived output, git-ignored; `exports/` can hold web exports | No input to the design |

Page and component slugs are readable directory names, not identity. The IDs
in their headers identify designs through a rename or branch switch. Files in
managed directories whose names are not part of the generated schema belong
to the user and survive regeneration. Removing a page or component removes
its generated files; an unrelated note alongside them remains.

## FNX source and the hand-edit contract

FNX is a restricted, static JSX-like language, typed by `fnx.d.ts`. An
element is a scene node; its attributes are literal properties, and nested
elements are its children, in render order. The `id` attribute is the stable
node identity and stays with the same node when its properties or position
change. Layout and style are plain attributes, such as `layout="row"`,
`padding={16}` and `background="$Theme/surface"`; a color is `"#RRGGBB"` or a
`$Collection/Name` token, and `fnxColor("#RRGGBB")` inside a JSON value.
Components are named by `<Instance component="Button" />`. The JSON attributes
the plain ones stand for (`auto_layout`, `fills`, `style`) also load.

These hand edits survive the load and the next save (spec 0015 R12), in the
current layout and in the older one whose elements carry their ids inline
without an `.ids.json` sidecar:

- **Added elements.** Write the element without an `id`. The load mints one
  deterministically from the source, and the next save writes it into the
  element and the sidecar, so two checkouts never invent different
  identities. A copied element must drop its `id`; two elements with one
  explicit id are `id.duplicate`.
- **Changed values**, **removed elements** and **reordered elements**.
- **Media linked by path** (`asset="images/photo.png"`, see
  [Asset identity](#asset-identity)) and **fonts** dropped into `fonts/`.

Anything the loader cannot keep is a [diagnostic](#diagnostic-codes); nothing
is silently dropped. A design whose FNX does not parse or decode is left out
of the opened project with `design.unavailable`, the rest opens, and a save
leaves every file in its folder as it is until it is repaired (R13). The
printer is canonical and deterministic: a save reprints a design like a
formatter, so values survive and whitespace and comments do not. Raw binary
data never lives inside FNX or JSON.

### Hand-editing support matrix

| Tool | Round-trip safe? |
| --- | --- |
| Text editors, diff tools, agents editing FNX and JSON | Yes — the contract above |
| JSON edits to `doc/*.json` | Yes, as valid JSON with ids preserved |
| Prettier and other formatters on `.fnx` | No — the seeded `.prettierignore` keeps them away; the engine printer is the one canonical form |
| A web export opened in a browser | View only; nothing reads it back |

## Diagnostic codes

A finding from reading a project is a record: `severity`, `code`, `message`,
and where known `file` (project-relative), `line`, `column` and `node_id`.
The editor and the headless engine report them when a project opens, and
`fanta-check <project> [--json]` reports them for a whole project without
writing anything: exit status 0 with no errors, 1 with errors, 2 when the
folder is not a project. A web export lists them under `warnings` in its
`report.json`. The cases under `crates/fanta-format/tests/corpus` show what
each kind of outside edit produces. A code is permanent: new codes are
added, and an existing code never changes meaning.

| Code | Meaning |
| --- | --- |
| `asset.damaged` | An asset file the load cannot use: a file in `assets/` whose bytes differ from its record in `assets/index.json`, which is then not loaded; a file in `assets/` that is a symbolic link resolving outside the project, which is never read; a file linked by path that is not an image, video or sound by both its extension and its content (such as `.env` or `.git/config`), which is never loaded, so no save, copy or export holds it; or, when the editor or the engine opens the project, an image linked by path whose file does not decode. The finding names the file and each node that shows a placeholder for it; a save leaves the file and its index record as they are, even when the file is repaired before the save |
| `asset.unindexed` | A file in `assets/` named by an asset id that `assets/index.json` does not list (warning). It is loaded, and the next save lists it |
| `edit.not_kept` | In a web-storage project, a hand edit to a node's SVG or CSS could not be applied, or sits where the loader does not read (an inline `style`); the next save does not keep it |
| `edit.selector_outside_dialect` | In a web-storage project, a CSS rule's selector is not a single node id; the next save does not keep the rule |
| `id.duplicate` | The same `id` is on two elements of one design SVG or FNX source |
| `id.not_a_node` | In a web-storage project, an `id` in the SVG or CSS is not a node id |
| `design.unavailable` | A page or component is left out of the opened project because a file in its folder does not parse, its FNX source does not decode, or, for a component master, the page or component it is placed in is left out. The finding names the folder; a save leaves every file in it as it is, and the design comes back once the file is repaired |
| `snapshot.unavailable` | A save was written without the snapshots that would let it be undone, because git is not installed or failed. The message says why |
| `font.substituted` | Text renders in another font than the family it names, because no font in the project's `fonts/` folder, the bundled fonts or the installed fonts provides it; the message names the family and the font used instead. Also a file or folder in `fonts/` that is not used: a linked folder (`fonts` itself included), a link to a file outside the project, a file over 32 MiB, a file that is not a readable font, a different file for a family another open project registered first, or any file when the cloud engine opens the project, which it does without the project's fonts. The finding names the file or folder |
| `load.failed` | The project does not load, for a reason no other finding explains |
| `load.omitted_geometry` | Auto-layout geometry left out of the source could not be solved on load |
| `manifest.file_missing` | A design's `page.fnx`, `master.fnx` or, in a web-storage project, `nodes.json` is gone (error), or a web-storage design's SVG or stylesheet is gone (warning) |
| `parse.conflict_marker` | Unresolved merge-conflict markers in a project file |
| `parse.css` | A stylesheet has unbalanced braces |
| `parse.fnx` | A design's FNX source (`page.fnx`, `master.fnx`) does not parse, or imports a stylesheet that is not there; its design is left out of the opened project and a save leaves the file as it is |
| `parse.fss` | A design's stylesheet (`page.fss`, `master.fss`) does not parse; its design is left out in the same way |
| `styles.unused` | A rule of a stylesheet names no layer, or the source does not import the stylesheet |
| `parse.json` | A project JSON file is not valid JSON |
| `parse.svg` | A web-storage design's SVG is not well-formed; its design is left out and a save leaves the file as it is |
| `record.missing` | In a web-storage project, an element or rule names a node that has no record in `nodes.json` |
| `record.no_element` | In a web-storage project, a node the web export draws has no element in its design's SVG; removing an element does not delete the node |
| `record.unreadable` | In a web-storage project, a `nodes.json` record does not decode as a node |
| `ref.ambiguous_token` | In a web-storage project, two variables produce the same CSS token; `var()` edits resolve to the first |
| `ref.asset_outside_project` | An `asset` names something that is not a file inside the project: an absolute path, a `..` segment, a URL, or a symlink that leads out of it. It is never read; the node shows a placeholder, and a save keeps the value as written |
| `ref.missing_asset` | The asset index lists a file that is gone, a file an `asset` links by path is not in the project, or a node paints an image the project does not hold |
| `ref.missing_component` | An instance of a component the project does not define |
| `ref.missing_token` | In a web-storage project, a `var()` names a token no variable produces; the fallback is kept unbound |
| `source.unknown_attribute` | An attribute on an FNX element is not in the vocabulary; it is preserved and ignored by the renderer |

## Asset identity

New asset IDs are the first 128 bits of SHA-256 of the original bytes. The
index stores the full 256-bit digest and byte length, keyed by ID:

```json
{
  "version": 1,
  "assets": {
    "<asset-id>": { "size": 123, "sha256": "<64 lowercase hex digits>" }
  }
}
```

Identical bytes deduplicate. Fanta verifies the full digest on read, including
when a damaged file has the original length: a damaged file is not loaded
(`asset.damaged`), and a file named by an ID the index does not list loads
and is listed by the next save (`asset.unindexed`). Older projects without an
index remain readable; their existing IDs are preserved and indexed on the
next save. Media type detection uses a bounded signature probe to choose a
readable family and extension. A latent tensor can use the same store with a
versioned format handler; its source reference remains a small asset ID.

An `asset` in FNX source can also name a file by its path relative to the
project root, as in `<Image asset="images/photo.png" … />` or an image
fill (ADR 0033). The loader reads the file, gives it an ID minted from the
path and the bytes, so a link never shares an ID with another link or with
a stored asset, and records the path in `doc/asset_library.json`
(`"path"`). A save writes the path back and leaves the file where it is: it
is never copied into `assets/` or listed in the index. A save into a folder
that does not hold the file (Save As, a new project, an import, the web
export) stores a linked image, video or sound in that folder's `assets/`
and names it by ID instead. A linked file that is not an image, video or
sound, such as `.env`, is not loaded, so no save, copy or export holds it.
Its extension must be one for the kind of media its content is, such as
`.png`, `.jpg`, `.svg`, `.mp4`, `.mov`, `.webm`, `.mp3`, `.wav`, `.ogg` or
`.flac`, because some text starts like media: a UTF-16 file starts like an
MP3. An image in a dot-folder loads like any other. A path that leaves the project is refused and never read, and a
linked file that is gone keeps a placeholder until it is back.

## Editing and recovery

Keep `fanta.json`, a design's FNX file, its `.ids.json` sidecar and any
referenced assets in the same commit. Save valid JSON and FNX before
switching branches. The running editor debounces file events, checks content
hashes, and reconciles changed artifacts. A concurrent canvas and file edit is
merged when the changes do not overlap; an overlap is shown as a conflict and
is never silently overwritten.

Changed project files are written through temporary files and atomic renames.
A multi-file change uses the ignored `.fanta-transaction/` journal. Opening a
project replays an interrupted transaction only when its expected old/new
hashes still match; otherwise it reports a recovery error instead of choosing
one version. Unchanged generated design files are not rewritten. Save can seed
missing editor support files or upgrade exact previous seeds; customized support
files remain preserved. Do not edit or commit `.fanta-transaction/`.

## Web export

The web files are an export, generated on demand from the loaded design
(spec 0015 R14, ADR 0032): an SVG and a stylesheet per page and component
master (`page.svg`, `page.css`, `master.svg`, `master.css`), `nodes.json`
records, `design.css`, `tokens.css`, `index.html`, the dependency-free viewer
(`viewer.js`), the browser canvas (`canvas.js`, `editor.js`), `pages.js` and
`report.json`. `fanta-site --plain <project> <output>` writes them, and refuses
an output inside the project other than its git-ignored `exports/` folder, and
any folder that is not empty and not a previous export. `script/serve-project`
serves such an export in a browser and exports again when the project
changes, and the Claude Code plugin's pane draws from one under
`exports/claude-pane/`. Nothing reads an export back as source: edit the FNX
and JSON in the project. Saving from the browser canvas is switched off.

## Web-storage projects

From spec 0007 (2026-11-10) until spec 0015, Fanta saved projects as
web files (ADR 0027): `fanta.json` says `"storage": "web"`, each
design folder holds `page.svg` (or `master.svg`), its stylesheet,
`nodes.json` and, for pages, `map.json`, and the root holds the viewer
files listed under *Web export*. Such a project opens as before: the
`nodes.json` records are read first, then the SVG and CSS values a person
edited are laid over them. Its next save converts it to FNX source and JSON,
removes those web files, root viewer files included, and writes a manifest
without `storage`. A design the load left out (`design.unavailable`) keeps
its web files, and the manifest keeps `"storage": "web"` so they are still
read, until a save after the repair converts it too. A design folder that
already holds `page.fnx` or `master.fnx` is read from that source alone: web
files left beside it are ignored, and a later save removes them. The
web-storage reader stays until a decision record removes it.

## Format modules

The document format registry routes native project folders and `.fant`
snapshots and accepts additional import/export handlers. The binary media
registry contains ordered, bounded byte probes and declares each format's
import, export, display, edit, and version capabilities. An application adds
a new handler at its boundary; project persistence does not need a new
file-extension switch. The editor registers `.fig` import alongside the native
handlers and materializes imported `.fig` and `.fant` files into editable
projects. Imported source files remain untouched.

## Why the writer and watcher work this way

The project files are authoritative. The in-memory document is a fast editing
projection, so a save checks each source file's last observed digest before
committing a canvas patch. That prevents an edit made by an external tool from
being silently replaced by a delayed autosave. Shared JSON and the asset index
are checked separately. The writer compares bytes before scheduling a rename,
and only removes generated files that belong to a deleted or regenerated
artifact.

The watcher queues events even during a save, then hashes the changed path.
An event is an echo only when its bytes exactly match the writer's committed
digest. Clean external changes to a design's files reload the changed designs;
unsaved canvas edits use a three-way merge. Invalid source leaves the last
valid canvas on screen and raises a conflict for review.

The short asset ID preserves compatibility with existing `AssetId` references.
The full SHA-256 digest in `assets/index.json` validates contents and catches
an ID collision; the same bytes are stored once. The multi-file journal lets a
restart complete a save that stopped between atomic file renames.

## Current limits

- The Code workspace edits FNX and JSON sources in place. External editors
  and agents use the same reconciliation boundary. See
  [Projects, pages and source](capabilities.md#projects-pages-and-source).
- A save reprints every design canonically, so comments and formatting in a
  hand-edited `.fnx` do not survive the next canvas save; incremental
  per-artifact writes remain performance work for very large projects.
- A web export draws nodes beyond the SVG subset as images, and text wrapping
  in a browser is approximated; the engine shapes text.
- A Git branch switch that changes the project ID requires opening that
  project as a different project. A moved project can be relinked from Recents
  only when its manifest carries the same stored project ID.
- File-system hash checks are performed immediately before commits, but
  operating systems do not provide a portable compare-and-rename operation.
  Another process writing the exact same path in the interval between the
  check and rename can still race the save. The journal and next watcher
  event recover or report the resulting divergence.
