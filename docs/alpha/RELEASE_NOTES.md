# Fanta v2 — unreleased

- Added layer-anchored AI Review findings, review drafts and explicit undoable suggested fixes.
- Added live update controls in Settings, About, the app menu and the command palette.
- Added enum/image variables, conditional prototype branches and variable arithmetic.
- Added clip settings, portable Motion JSON and Figma Motion JSON exports.
- Added motion exports as a Claude Motion Stage package, MP4 (with ffmpeg), GIF and PNG frames.
- Improved vector path joining, closing, simplification, segment bending and anchor editing.
- Improved canvas speed on image-heavy pages: images decode off the render thread, at the size they are drawn.
- Added a website export, from the command line and from Design › Export Website…, that plays the prototype and can ask for a password on Vercel, Cloudflare Pages, Netlify or a local preview.
- Added Design › Export Code… and the `fanta-codegen` command: React and React Native (Expo) components and screens with a Tailwind theme from the design's variables, Storybook stories, and golden-render, accessibility and flow tests.
- Added the terminal panel back outside the Mac App Store build (View › Terminal).
- Changed saving back to FNX source: web-storage projects convert on their next save, and web files are an export.
- Added images linked by project path and fonts loaded from a project's `fonts/` folder.
- Removed the unused RevenueCat integration; current billing uses Polar on the web.

Release signing setup, backend feed verification, Fanta-JS playback/packaging and
installed-app acceptance remain required before publishing v2. Trigger inputs
and the state-machine view are deferred.

# Fanta 0.1.0-alpha.1

> Historical September 2026 release report. Unsigned-install guidance, tool inventory and Code descriptions below apply to the dated builds. Use [Public Alpha installation](PUBLIC_ALPHA.md), the [capability guide](../fanta/capabilities.md) and [agent quickstart](../fanta/agent-quickstart.md) for current guidance. Original evidence is preserved.

**Your design is code.**

> A Fanta project is a git-tracked folder of .fnx source. Every canvas edit is a
> reviewable change; every source edit reloads the canvas.

Those two lines are quoted verbatim from `HERO_HEADLINE` and `HERO_SUBTITLE` in
`crates/workspace/src/welcome.rs`, so this document and the app say the same
thing. It is also the whole product. Open a `.fig` or start a new design and
Fanta writes a project folder — `fanta.json`, a `pages/` tree of `.fnx` source,
`components/`, an `AGENTS.md` seed — and `git init`s it. You draw on a canvas;
the folder changes; `git diff` shows you what you did. An agent editing the same
folder is doing exactly what your cursor does.

Every feature sentence below was re-checked against the working tree of
`perf/large-documents-ai-alignment` — the uncommitted work on top of
`16309b2` — by grepping for the thing it claims. Where something was measured,
the number is the measurement and the command that produced it, and the commit
it was taken at. **A release binary has now been built from this tree and
driven**: on 2026-09-09, `cargo build --release -p fanta` produced
`target/release/fanta` (`Fanta: v0.1.0-alpha.1+stable.8f43236…`), and it was
driven entirely over its own live MCP server on macOS 26.6.2, aarch64, 36 GiB —
`script/smoke-mcp` passing **18 of 18, exit 0**, two documents opened, roughly
forty operations issued. Timing, memory, the tool list, the design ops and the
log are measurements of that binary and are dated where they appear; anything
older is attributed to the build it came from. **Nothing was clicked** — no
menu, no toolbar, no keyboard, no drag — so every mouse-reachable claim here is
still a source reading.
Where nothing was run, [`KNOWN_ISSUES.md`](KNOWN_ISSUES.md) and
[`REHEARSAL.md`](REHEARSAL.md) say so instead — and `REHEARSAL.md`'s "could not
verify" rows are not restated here as features.

## Install

The DMG is **ad-hoc signed** unless it was built with Developer ID credentials,
so macOS will refuse to open it on first launch. Every tester hits this in the
first minute. It is expected, and there are two ways past it.

1. Download `Fanta.dmg`, open it, drag **Fanta** to Applications.
2. Double-click Fanta. macOS shows an unverified-developer dialog — some
   wording of *"Apple could not verify 'Fanta' is free of malware that may harm
   your Mac or compromise your privacy"*, or on older systems
   *"Fanta cannot be opened because the developer cannot be verified"*. Click
   **Done** (or **Cancel**). Do not click *Move to Trash*.
3. Open **System Settings > Privacy & Security**, scroll down to the Security
   section, and you will see *"Fanta was blocked to protect your Mac."* Click
   **Open Anyway** next to it, authenticate, and confirm **Open Anyway** in the
   dialog that follows.
4. Fanta launches. You only do this once.

Or skip the whole dance from a terminal, which strips the quarantine attribute
the download put on the bundle:

```
xattr -dr com.apple.quarantine /Applications/Fanta.app
```

**Apple Silicon only.** `script/bundle-mac` builds for the host triple and this
alpha was built on `aarch64-apple-darwin`; no Intel or universal DMG is
produced.

**macOS version: only one has been tested.** The build machine runs macOS
26.6.2 and that is the only version this alpha has been launched on. The
compiler deployment target is `10.15.7` (`crates/fanta/build.rs`) and the bundle
declares no `LSMinimumSystemVersion`, so nothing in the build *stops* an older
macOS from opening it — but nobody has tried, and this is not a support claim.

## Connect Claude Code or Codex

Fanta runs a local MCP server over a Unix socket whenever the app is open. It is
**on by default** (`FantaLiveMcpSettings` defaults `enabled` to `true` in
`crates/fig_viewer/src/live_mcp.rs`); turn it off with
`"fanta_live_mcp": { "enabled": false }` in settings. `fanta --mcp-stdio`
bridges a stdio MCP client onto that socket, and it is documented in
`fanta --help`.

Open the intended project in Fanta and use **Connect Codex or Claude Code**
from its design menu, or the welcome page's copy buttons. The generated
instructions use the running executable and include its `--user-data-dir`,
so the bridge connects to that Fanta instance.

Claude Code — run the copied command from the project directory. It uses
`claude mcp add --scope project --transport stdio` to register Fanta for that
project.

Codex — paste the copied `[mcp_servers.fanta]` block into the project's
`.codex/config.toml` and trust the project. Keep Fanta running with the design
open, restart the agent, check `/mcp`, and call `get_editor_state` to verify
the connection.

**What to expect when it works.** The client's handshake completes, and the
Fanta window raises a toast reading *"Agent connected: &lt;client name&gt;"*.
`tools/list` returns six tools, scoped to whichever design is focused
(`server.add_tool(…)` in `crates/fig_viewer/src/live_mcp.rs`):

| Tool | What it does |
|---|---|
| `get_editor_state` | project root, pages, which page is active, each page's source file, the selection and its bounds; pass `empty_space: [w, h]` to also get a free spot for a new frame |
| `get_guidelines` | Fanta's design guidelines for agents (`design_surface::DESIGN_GUIDELINES`); read once per session |
| `batch_get` | reads nodes; with no `ids` it lists the active page's tree at `depth: 2` |
| `batch_design` | applies a list of design operations to the canvas as one undo step — the `design_surface::DesignOp` vocabulary, from `create_node` to `group`, `align` and `create_component` |
| `get_screenshot` | renders the open page (or a node) to PNG |
| `read_fnx_source` | returns a slice of a `.fnx` file — 64 KiB by default, 1 MiB ceiling |

All six were exercised against the release build of this tree on 2026-09-09:
`tools/list` returned the six names, `get_guidelines` answered with 4,075
characters, `read_fnx_source` returned 60,719 characters for a page that used to
come back as 43 MB, and `get_screenshot` rendered both test documents in under
0.2 s. `script/smoke-mcp` itself still drives exactly one op, `create_node`; the
rest of the `batch_design` vocabulary was driven by hand over MCP in the same
session — twelve of the fourteen new ops, on both documents, all succeeding.
`set_index` and `frame_selection` were not among them.

**What to expect when it does not.** With the app closed, the bridge prints one
line and exits 2 rather than pretending to be connected:

```
Fanta is not running, or its live MCP server is off (settings: fanta_live_mcp.enabled)
```

## Every canvas edit is a git diff

Canvas edits **autosave**. About a second after you stop editing
(`AUTOSAVE_DEBOUNCE`, `crates/fig_viewer/src/view.rs`) the document is written
into the project folder — no `cmd-s` needed, though `cmd-s` still works. The
debounce stands down while the pointer is down, while a text session is open,
while a prototype is playing and while a keyframe is being dragged
(`autosave_allowed`), so what lands on disk is a finished edit rather than a
frame of a drag.

A new project is `git init`-ed the first time it is written
(`git_init_if_needed`, `crates/fig_viewer/src/document.rs`) unless it
already sits inside a repository, in which case its changes show up in the
repository you already have. That call shells out to `git` on `PATH`, and a
failure is logged and swallowed so that a save never fails because version
control is unavailable — which on a Mac with no Xcode Command Line Tools means
the design saves and the folder is *not* a repository. See
[`KNOWN_ISSUES.md`](KNOWN_ISSUES.md).

That loop was measured on a live document at `fe2612c`, not asserted. One
rectangle created over MCP by an outside process, nobody at the keyboard, on the
**first** edit after importing a 9.6 MB `.fig`:

```
 doc/metadata.json          | 2 +-
 pages/page-1/page.fnx      | 1 +
 pages/page-1/page.ids.json | 7 +++++++
 3 files changed, 9 insertions(+), 1 deletion(-)
```

and the `page.fnx` half of that diff is one readable line:

```diff
+      <Rect blend_mode="normal" fills={[{"kind": "solid", "color": fnxColor("#FF3B30")}]} height={80.0} name="smoke-mcp rectangle" opacity={1.0} width={120.0} x={0.0} y={0.0} />
```

The same edit against the previous build produced **25,311 insertions and
25,310 deletions**. The cause was float formatting, not content: `serde_json`'s
default number parser is accurate only to within 1 ULP, so a float printed by
the import path came back one bit different from the same float printed by the
save path. Both `fanta-fnx` and `fanta-format` now enable serde_json's
`float_roundtrip` feature, and `fanta.json` no longer carries a per-save
timestamp, which took it out of the diff entirely.

The write behind that diff changed on this branch, and the diff has been
re-taken through the new path. `FigItem::save` now persists
`Doc::clone_for_persist()` — the
document without its undo history and selection, which were never written —
through `fanta_format::write_project_tree_cached`, which fingerprints each
page and component and reuses last save's bytes for any design that did not
change (`ProjectWriteCache`, `crates/fanta-format/src/project/write.rs`). The
crate's contract, and its tests (`tests/write_cache.rs`), is that the bytes are
identical to a cold write and that the same write-if-changed and prune steps
still run. On 2026-09-09 that is what `git status` reported after an MCP edit to
the release build of this tree, on a freshly materialised project with a
committed baseline: exactly `doc/metadata.json`, `pages/page-1/page.fnx` and
`pages/page-1/page.ids.json`, three files, no `fanta.json`, with `page.fnx`'s
mtime moving 2.5 s after the edit and no `cmd-s` at any point.

Editing `.fnx` in your own editor works in the other direction: the canvas
reloads and names the file that changed — *"&lt;file&gt; changed on disk —
canvas updated"*, or *"… merged into your unsaved canvas edits"* if you had
uncommitted canvas work.

## What else is in this build

A warning about this section: it is a list of what the code contains, not a list
of what was tested. The canvas operations that have been driven end to end are
the ones `script/smoke-mcp` performs — create a rectangle with a fill, read it
back, render it, and watch it reach git — plus the twelve design ops driven by
hand over MCP on 2026-09-09 (`set_auto_layout`, `align`, `distribute`, `group`,
`ungroup`, `set_text_style`, `set_stroke`, `set_shadow`, `rotate`, `duplicate`,
`create_component`, `create_instance`). **Everything a pointer or a key reaches
is still a source reading**, because nothing was clicked in any build of this
tree. [`SMOKE.md`](SMOKE.md) is the checklist that would turn those into claims.

- **Canvas editing**: shapes, frames, text, selection and transforms, auto
  layout (horizontal and vertical only — grid is ignored, see Known Issues),
  gradients, shadows and blurs (four effect kinds only), components and
  instances, and variables with modes (`variable_binding.rs`,
  `mode_overrides.rs`).
- **Group, Frame selection and Ungroup** — `cmd-g`, `cmd-alt-g` and
  `cmd-shift-g` (`assets/keymaps/default-macos.json`), the toolbar's commands
  of the same names and the layers context menu, all built by
  `crates/fig_viewer/src/structure.rs` as one undo step each. Members keep
  their world position; a page, a component master or (for ungroup) an
  instance is refused with a canvas notice. New on this branch; unit-tested,
  never pressed.
- **Pasting an image** from another app, or a `png`/`jpg`/`jpeg`/`webp`/`gif`/
  `bmp`/`tiff`/`tif` file from Finder, places it as a bitmap layer centred on the
  viewport and adds it to the project's assets (`paste_selected_nodes` and
  `paste_image`, `crates/fig_viewer/src/view.rs`). Other file types are still
  ignored. New on this branch; source reading.
- **Toolbar AI commands** (*Generate a design*, *Replace content*, *Rewrite
  text*, *Translate text*, *Rename layers*) and the toolbar's AI box open a
  draft in the Agent Panel, prefixed with the page and selection, that you
  still have to send (`route_toolbar_agent_prompt`, `view.rs`). *Remove
  background* and *Generate an image* say they are unavailable.
- **Large-document paths reworked**, all as source readings: the render
  thread receives per-node patches for a drag instead of a scene copy
  (`ScenePatch`, `crates/fig_viewer/src/canvas.rs`), the layers panel builds
  only the rows it can show (`gpui_adapters/layers.rs::layers_tree`), images
  decode on first draw under a 1.5 GiB cap (`fanta_render::asset::LazyAssetResolver`),
  selections over 512 layers draw one outline (`SELECTION_OUTLINE_CAP`), and
  the `.fig` importer no longer decodes `byte[]` fields one value per byte or
  deep-clones the change tree to resolve shared styles
  (`crates/fanta-fig-interop`). The app as a whole has now been timed on
  2026-09-09 — a 9.6 MB `.fig` reaches an answering canvas in 2.1–2.4 s and a
  128 MB one in 48.5–54.1 s, settling at about 2.0 GiB either way — but nothing
  in those runs attributes a figure to one of these changes, and the drag path
  in particular has never had a drag: see [`KNOWN_ISSUES.md`](KNOWN_ISSUES.md).
- **Prototype flows and presentation**, motion clips with a timeline, and pinned
  comments. These are compiled in but were **not exercised** in the alpha smoke
  run at all; treat them as unverified.
- **A read-only Code tab** showing the `.fnx` and JSON behind what is on screen,
  with the file path, following the canvas selection.
- **Export** to PNG, JPG, SVG and PDF (`ExportFormat`,
  `crates/fig_viewer/src/export.rs`), from the inspector, into
  `<project>/exports/`.
- **A built-in agent panel**. Point it at your own Anthropic API key in the
  agent panel's settings; signing in additionally enables the managed Fanta
  provider.
- **File > Review Changes** and **File > Commit…**
  (`crates/fanta/src/fanta/app_menus.rs`) open the project diff and the commit flow
  on the design folder itself.
- **A working Edit menu on the canvas**: Undo, Redo, Cut, Copy, Paste and
  Select All are wired to the canvas, not only to text editors.

## What came out of the binary

Two cut waves ran before this alpha. Every number here was measured against this
repository just now, with the command that produced it.

- **80 workspace members deleted: 259 → 179.** Counted just now from the
  `members` list in `Cargo.toml` at `d25c2a8~1` and at `16309b2`.
- **375,496 lines deleted across 1,292 files.** `git diff --shortstat
  d25c2a8~1 HEAD`, re-run just now. The insertion side of that stat is not
  quoted, because it moves every time one of these documents is edited.
- **164 of the 179 workspace members link into the app binary**, inside a
  **904-crate** total dependency graph. Re-measured just now with
  `cargo tree -p fanta --edges normal --offline`, intersected against the package
  name in each member's `Cargo.toml`. The fifteen members that do not link are
  `etw_tracing`, `eval_utils`, `go_to_line`, `gpui_linux`, `gpui_web`,
  `gpui_wgpu`, `gpui_windows`, `json_schema_store`, `languages`,
  `markdown_preview`, `outline`, `outline_panel`, `project_panel`, `vim` and
  `windows_resources`. The equivalent figure before the cuts is not quoted here,
  because measuring it would require checking out the old tree.
- **No longer linked into the app binary.** Each of these was checked by name
  against that dependency list and is absent: `debugger_ui`, `vim`, `zeta`
  (edit prediction), `copilot`, `collab`, `livekit_client`, `dev_container`,
  `file_finder`, `project_panel`, `outline_panel`, `onboarding`,
  `extension_host`, `edit_prediction_button`, `wasmtime` and `aws-sdk-s3`.
  Some still exist as workspace members — the claim is that the app does not
  link them, not that the directories are gone. `terminal_view` **is** still
  linked, deliberately: an external ACP agent runs in one.
- **Fanta registers six grammars and zero language servers.** `fanta_languages`
  registers `fnx`, `tsx`, `typescript`, `json`, `jsonc` and `regex` for syntax
  highlighting, with no LSP adapters, no toolchain listers and no task providers
  — which is what stops the app downloading Node and starting a TypeScript
  server when you open a design.
- **The shipped binary is stripped** by `script/bundle-mac`, and the same script
  always emits `fanta.dwarf`. The stripped binary's size has **not** been
  measured for this DMG; an earlier wave recorded 350 MB → 263 MB and that
  figure is not re-quoted as current.

## Known issues

[`KNOWN_ISSUES.md`](KNOWN_ISSUES.md) is the honest list and it is not short.
The headlines: parts of the toolbar and inspector are visible but not wired up
and say so when clicked; cross-document paste does not work; nothing on this
branch that needs a mouse or a keyboard — Group/Ungroup by shortcut, image
paste, the toolbar, the agent panel — has been driven in a running build;
memory still spikes by gigabytes on the first edit to a large document, and
`batch_get` cannot list the children of a very wide page at all until the
pagination in this same change is exercised; and the first launch goes through
macOS Gatekeeper. A design
project Fanta scaffolded opens without the Restricted Mode prompt; a folder that
is *not* a design project — and a design project whose copied `.git` carries
anything this build does not recognise as inert — still raises it, and that
dialog cannot be dismissed with Escape.

## What was verified for this release

The external-agent loop was proven mechanically against a live document by
[`script/smoke-mcp`](../../script/smoke-mcp): 18 assertions covering the
handshake, `ping`, the tool list, editor state naming each page's source file,
`read_fnx_source`, `batch_design` creating a node, the canvas going dirty, the
autosave reaching disk, the resulting git diff, `get_screenshot` and
`batch_get`. At `fe2612c` it was run twice against the built binary on a project
freshly imported from a 9.6 MB `.fig` — the second time after a full quit and a
cold reload of the 43 MB page — and passed **18 of 18** both times, exit 0. The
Unix-socket fallback (`--socket`) passed 18/18 earlier, at `6e14229`, and has
not been re-run since. It also fails correctly: pointed at a directory that is
not a repository, or at a path that is not an executable, it reports the failed
assertion and exits 1.

**The release build has since been made and smoke-tested.** `script/bundle-mac`
at `16309b2` exited 0, and `script/smoke-mcp` was then run twice against the
shipped app installed at `/Applications/Fanta.app` — once reusing a running
instance, once launching it cold — and passed **18 of 18** both times. So the
loop is proven in the artefact a tester downloads, not only in a dev build. The
one thing that build cannot prove about itself is Gatekeeper: it was never
downloaded through a browser, so it carries no quarantine attribute and the
"Apple could not verify" dialog above has still never been seen. Row G of
[`SMOKE.md`](SMOKE.md) is the only way to settle that.

Both paragraphs above are history: they describe binaries built at `fe2612c`
and `16309b2`, and they are left as written.

**`perf/large-documents-ai-alignment` has now been driven too.** On 2026-09-09,
`cargo build --release -p fanta` produced `target/release/fanta` from this tree
and `script/smoke-mcp` was run against it on a freshly materialised project with
a committed baseline: **18 of 18 assertions, exit 0**. Its `tools/list`
assertion checks that the **six** names in `REQUIRED_TOOLS` are present, not
that there are six (`script/smoke-mcp`), and all six came back —
`batch_design, batch_get, get_editor_state, get_guidelines, get_screenshot,
read_fnx_source`. Its one `batch_design` op, `create_node`, is unchanged.
`read_fnx_source` returned 60,719 characters for the active page; the MCP edit
reached `page.fnx` on disk with no `cmd-s`, its mtime moving after 2.5 s; and it
showed up as a git diff of exactly three files — `doc/metadata.json`,
`pages/page-1/page.fnx`, `pages/page-1/page.ids.json`.

Beyond the script, that binary was driven by hand over MCP on two documents: the
9.6 MB, 29,301-node `basic.fig` (2.1 s and 2.4 s to an answering canvas,
settling at 2004 and 2173 MiB) and a 128 MB, 40,141-node, 31-page community UI
kit that this project had never opened before (48.5 s, 48.6 s and 54.1 s,
settling at 1952–1960 MiB, with the first edit and its autosave taking it to
5788 MiB and later autosaves bringing it back to 5087 MiB). Twelve of the
fourteen new design ops were issued on both documents and all succeeded;
`create_component` wrote a real `components/drive-card/master.fnx` to disk
through the autosave. Driving also found a defect the unit tests could not:
`batch_get` at `depth: 1` with `include_geometry: false` on the UI kit's active
page produced 967,017 bytes and was refused for exceeding the 262,144-byte cap,
with no pagination to fall back on — see [`KNOWN_ISSUES.md`](KNOWN_ISSUES.md),
and [`REHEARSAL.md`](REHEARSAL.md)'s 2026-09-09 section for the full run.

The CLI checks below were re-run against the `16309b2` release binary, not
carried over from the debug build.

- `fanta --version` → `fanta 0.1.0-alpha.1`.
- `fanta --help | grep -ic fanta` → `0`, and `--mcp-stdio` appears in that help
  output. The flag is no longer `hide = true` — verified in the tree just now at
  `crates/fanta/src/main.rs:1598`.
- `fanta --system-specs` → `Fanta System Specs (from CLI):` /
  `Fanta: v0.1.0-alpha.1+stable.<sha> (debug build)`. No `Fanta` anywhere. Still
  true of the release binary built from this tree on 2026-09-09, which prints
  `Fanta: v0.1.0-alpha.1+stable.8f43236…`; the rehearsal's `Fanta: v0.1.0…` on
  that line is gone.
- `fanta --dump-all-actions` → **1,031** actions, of which **929** survived
  `HIDDEN_NAMESPACES` and `hide_action_types`, **44** of those in the `fanta`
  namespace, with **zero** matches for "vim", "debugger", "project panel" or
  "new file" — and one for "terminal", `agent: new terminal thread`, which is a
  real feature rather than a leftover. This is a derivation over the action
  registry, **not** the palette as a human sees it: nobody has typed into the
  palette in a running build. What *was* re-checked in the tree just now is the
  filter itself — `crates/fanta/src/main.rs` hides the `terminal`, `terminal_panel`
  and `vim` namespaces, and `hide_action_types` names `workspace::NewFile`,
  `NewFileSplit`, `NewFileSplitHorizontal`, `NewFileSplitVertical` and
  `pane::RevealInProjectPanel`, which are exactly the four rows the rehearsal
  recorded as failing.

Measured against the tree just now rather than against a binary: 179 workspace
members, 164 of them linked, a 904-crate graph, and the deletion totals above.
`~/Library/Logs/Fanta/Fanta.log` holds **13 ERROR lines — twelve `language not
found`, one `scene too large`** — **zero** `didn't find an action` lines, and no
panic beyond `panic handler registered`, counted over a 103 KB log of five
launches of an older binary. **All thirteen pre-date 2026-09-09.** Across every
run that day — six launches of the release build, two documents, roughly forty
MCP operations, several screenshots and many autosaves — the log gained **zero
ERROR lines, zero panics and zero `language not found` lines**. The
once-per-launch `agent_ui/src/message_editor.rs` `language not found` ERROR no
longer fires.

Everything behind a mouse click — the welcome page as rendered, the menus,
drawing with a tool, undo/redo by hand, the toolbar, the in-app agent panel, a
DMG and the Gatekeeper dance — was **not** exercised in any build of this tree. [`REHEARSAL.md`](REHEARSAL.md) is the row-by-row record
of what was and was not driven, and [`SMOKE.md`](SMOKE.md) is the checklist a
human still has to walk before this DMG goes out.
