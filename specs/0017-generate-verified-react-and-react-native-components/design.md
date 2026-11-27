# Design: Generate verified React and React Native components

## Approach

Three pieces, each in the layer it belongs to:

| Piece | Where | Layer |
| --- | --- | --- |
| Generator: IR, theme, React and React Native emitters, stories, tests, manifest | new crate `crates/fanta-codegen` (lib `src/fanta_codegen.rs`, Apache-2.0) | persistence (Skia-free; uses `fanta-doc` and `fanta-format`'s CSS helpers) |
| CLI: open headlessly, render goldens, write safely | `fanta-codegen` bin in `crates/fanta-site` | hosts |
| App: Export Code, terminal | `crates/fanta` (composition root) | app |

The JavaScript and configuration templates are assets of `fanta-codegen`
(`include_str!`), per ADR 0036.

### Generator

`fanta_codegen::generate(doc, assets, options, render) -> Generation` returns
`files: BTreeMap<String, Vec<u8>>`, `goldens: Vec<GoldenRequest>` (story id,
node id, modes, scale) and the manifest. `render` is
`Option<&dyn fanta_format::WebRenderSource>` (re-exported at the crate root;
the `project` module is private), the trait `fanta-headless` already
implements, for raster fallbacks and boolean outlines. Nothing here renders
goldens.

The IR is built once from the settled document and both emitters read it:

- `CodeModule { theme, components, screens, assets, findings }`
- `CodeComponent { design ids (set, defs, roots), name, level, dir, props,
  interaction_axis, variants, stories }`
- `CodeNode { design_id, name, element (Box, Text, Image, Svg, Instance,
  Raster), layout (Flex, Grid, Free), sizing per axis (Fixed, Hug, Fill),
  position (InFlow, Absolute), declarations [(property, Token or Literal)],
  text, visible, mode_pins, instance, children, findings }`

Naming: the last `/` segment of the set or definition name, PascalCase,
unique ignoring case (folders on macOS and Windows and Storybook ids ignore
it), and never an identifier the generated files declare themselves (`App`,
`Default`, `Meta`, `Story`, `StoryObj`, another name's `<Name>Props`).
Story exports are unique by story id. Design names reach the code only as
string literals. Levels per R4. Variants: each member's tree is aligned with
the default member by the rule `componentize` uses (same kinds, same child
order); aligned members become one tree with per-member class sets emitted
through `cva`, and values that differ (plain text, image sources, vector
geometry, nested instances' props) picked per member. A vector painted in
one colour draws in `currentColor` with that colour as a class, so variants
and pseudo-classes change it. Nested instances must be of the same
component, rich text must match and vectors must have the same paths;
members that do not align become a switch, with a finding.
Instances: axis values and `prop_values` become props; an override on a node
a text or boolean property drives becomes that prop; any other override
inlines the expanded instance (`expand_instance`), with a finding. A button
with no text or image inside gets an `aria-label`: the layer's `label`
metadata, else the component's name (for its root) or the layer's name.

### Theme

Shared by both targets, under `theme/` in the workspace:

- `tokens.css`: `--<collection>-<variable>` per variable (names from
  `fanta_format`'s `slugify`, collisions suffixed `-2`, `-3` in id order),
  `:root` for the active or default mode, `.<collection>--<mode>` per mode,
  aliases as `var(--target)`, floats in `px` unless the variable feeds
  opacity, typography variables split into family, size, line height,
  weight and letter spacing, and one `@font-face` per copied font file.
- `tailwind.theme.cjs`: `theme.extend` with `colors`, `spacing`,
  `borderRadius`, `borderWidth`, `opacity`, `fontFamily` and `fontSize`
  tuples, all as `var()` values, plus a `px` spacing scale so web (16 px
  rem) and NativeWind (14 px rem) agree.
- `tokens.json`: the token list with modes, for tools.

The web package loads it with Tailwind 4's `@config`; the native package
spreads it into a Tailwind 3 configuration with `nativewind/preset`. A mode
pin on a frame becomes its mode class.

### Generated workspace

```
<out>/
  package.json            npm workspaces: web, native; scripts test, storybook
  package-lock.json       the dependency tree `npm ci` installs, a template too
  fanta-codegen.json      manifest: components, screens, file hashes, findings
  README.md               how to run, regenerate, and what is generated
  .gitignore              node_modules, builds and test output
  .github/workflows/design-system.yml
  theme/                  tokens.css, tailwind.theme.cjs, tokens.json, fonts/
  goldens/<story-id>.png  engine renders, scale 1
  web/                    React 19, Vite, Tailwind 4, Storybook 10, Playwright
    package.json          `<project slug>-web`, exact versions, exports src/index.ts
    index.html vite.config.ts tsconfig.json src/styles.css
    src/components/<level>/<Name>/{<Name>.tsx,<Name>.stories.tsx,index.ts}
    src/screens/<Screen>/{<Screen>.tsx,<Screen>.stories.tsx}
    src/app/{App.tsx,routes.ts} src/main.tsx src/index.ts src/lib/cn.ts
    src/lib/golden-frame.tsx  the story decorator: the golden's box and offset
    src/assets/               copied images and engine rasters
    .storybook/{main.ts,preview.tsx}
    tests/{golden,a11y,flows}.spec.ts tests/stories.json playwright.config.ts
  native/                 Expo (pinned SDK), NativeWind 4, expo-router,
                          react-native-svg, Storybook on react-native-web
    app/{_layout.tsx,index.tsx,<screen>.tsx}
    src/components/..., src/screens/...
    .storybook/ tests/ playwright.config.ts
```

Story ids are computed by the generator with Storybook's rule,
`toId(title, storyNameFromExport(export))`: the export name is start-cased
before both parts are sanitised, so `Atoms/Button` and `StateHover` give
`atoms-button--state-hover`. `goldens/<story-id>.png` and `tests/stories.json`
(story id, golden, width, height, offset) therefore need no Storybook run.
Each story renders inside a fixed box of the golden's size with the node at
the golden's offset (shadows and strokes outside the node's bounds
included): `src/lib/golden-frame.tsx` reads the box from `stories.json`, so
the CLI can correct sizes from the rendered goldens without touching the
stories. Interaction variants are rendered with their explicit prop, so the
golden test needs no pointer. A story per mode of each collection the
component or screen reads through custom properties (other than the one
`:root` carries) applies the mode class; a root that pins a collection's
mode gets none for it. Modes pinned around a root (a page, a section, the
component set's frame) are inherited as on the canvas: a screen's root
carries their classes, a component's stories apply them (and their golden
requests name them), and neither gets stories for those collections. Text
content, visibility and images bound to variables are written as the value
the canvas shows, so they give no mode stories and get a finding when their
variable changes by mode.

### Tests in the package

- `golden.spec.ts`: for every entry in `stories.json`, open
  `iframe.html?id=<id>` from the built Storybook at device scale 1 with
  animations off and fonts loaded, screenshot the story box with a
  transparent background, and compare with `goldens/<id>.png` through
  Playwright's `toHaveScreenshot` (`snapshotPathTemplate` points at
  `goldens/`, `updateSnapshots: "none"`, so a run never rewrites a design
  golden). The threshold and mismatch budgets are A4's calibration on the
  sample, on macOS: per-pixel threshold 0.1, `maxDiffPixelRatio` 0.02 (the
  worst small story, antialiased text on a 51 by 25 px badge, differs in
  1.73% of its pixels) and `maxDiffPixels` 200, as Playwright applies the
  smaller. The worst screen differs in 96 pixels; removing Welcome's
  outlined Sign out button changes 433 and swapping its variant 3,633, both
  under the 6,583 that 2% of a 390 by 844 screen would allow. The `web` job
  is the first run on Linux, whose text rasterization is not measured yet.
- `a11y.spec.ts`: `@axe-core/playwright` on every story's
  `#storybook-root`; serious and critical violations fail and name the rule.
- `flows.spec.ts`: one test per navigate-on-click reaction: open the source
  screen's route, click `[data-fanta-id=…]`, expect the target screen. It
  reads the links from `fanta-codegen.json`, whose screens also inherit the
  reactions inside the components they render (components without variants:
  a variant member's elements carry that member's ids). A reaction on a
  component's root is clicked through the instance, whose `data-fanta-id`
  the root takes.

The tests and Storybook are fixed templates (`crates/fanta-codegen/assets/`,
ADR 0036). Playwright serves the built Storybook and the built screens with
`vite preview`, one project each.

### React Native

Same IR. Elements map to `View`, `Text` (all text inside `Text`), `Image`,
`Pressable` and `react-native-svg`; `className` through NativeWind; modes by
the mode class on the root; `data-fanta-id` becomes `testID`. Grid becomes
nested flex rows; inset shadows, blend modes, masks and filters fall back to
the engine image. Stories run in Storybook's react-native-web framework, so
the golden, accessibility tests and Chromatic work as on the web, labelled
as a browser rendering.

### CLI

`fanta-codegen <project> <out> [--target web|native|all] [--offline]
[--font-dir <dir>] [--substitute FAMILY=REPLACEMENT]` in `crates/fanta-site`
(`--target` defaults to `web` until T4; the font flags are `fanta-site`'s):
open with `HeadlessProject`, build `ProjectRenderSource`, call `generate`,
then:

1. Refuse an output inside the project tree other than `exports/`, a
   non-empty output without `fanta-codegen.json`, and, before anything
   changes, a path to write or remove that passes through a symbolic link.
2. Write each file unless its bytes on disk differ from the hash the
   previous manifest recorded (an edit by the team), in which case keep it
   and report it. Goldens, stories and the manifest always refresh. Remove
   what the previous generation wrote and this one does not, unless edited.
3. Render each `GoldenRequest` with `fanta_headless::export::export_node`
   (`ExportSizing::Scale(1.0)`, a clone of the document with the story's
   modes active), offline: text draws with exactly the faces step 4 copies.
   `stories.json` takes each golden's size and the node's offset in it, and
   the manifest hashes every file, goldens and fonts included.
4. Resolve the faces the text uses with `FontLibrary` and `requested_faces`
   (bundled faces, `--font-dir` files and, without `--offline`,
   open-licensed downloads, as a shared website embeds them) and pass them
   to `generate` as `Options::fonts`.

`fanta_site::code::export_code(&HeadlessDocument, project, out, targets,
&SiteOptions)` runs the same steps on a document already in memory.

### App

`ExportCode` and `ExportWebsite` (spec 0016) live in `fanta_actions::fanta`
and the Design menu, handled in the `fanta` crate because `fig_viewer` may
not depend on hosts. Export Code clones the open document and assets,
generates in the background into `<project>/exports/code/`, shows a notice,
and offers "Open in Terminal", which calls `Workspace::spawn_in_terminal`
in the export folder.

The terminal: `TerminalPanel::load` returns to `initialize_panels` under
`not(feature = "mac_app_store")`; View › Terminal; `terminal_panel` and
`workspace::NewTerminal` leave the palette's hidden list; macOS
`` ctrl-` `` binds `terminal_panel::Toggle` again; the dead "Spawn Task"
item leaves the terminal's "+" menu.

### The proof

`script/prove-design-flow` builds the two CLIs, generates the sample design
system (`docs/samples/design-system`, an FNX project with light and dark
tokens, text styles, atoms, a molecule, an organism, two screens and the
navigation between them), installs with frozen lockfiles, builds both
Storybooks, runs the package tests on both, and exports the Expo web build.
The `web` job in Check runs it on Ubuntu.
`crates/fanta-site/examples/design_system_sample.rs` writes the sample with
layout solved by the engine's text shaper, as the editor saves it. The
lockfile is a template like the manifests it locks
(`crates/fanta-codegen/assets/package-lock.json`), so the script, the
generated workspace's CI and its team install the same packages with
`npm ci`; a `fanta-codegen` test checks it against the pinned versions.

## Interfaces and data

- `fanta_codegen::generate(&Doc, &BTreeMap<AssetId, Vec<u8>>, &Options, Option<&dyn WebRenderSource>) -> anyhow::Result<Generation>`
- `Options { targets, project_name, fonts }`; `Target::Native` is refused
  until T4. Each `FontFace { family, weight, italic, file, bytes }` is
  written to `theme/fonts/<file>` and declared in `tokens.css`.
- Manifest `fanta-codegen.json`: `{ "format": "fanta-codegen", "version": 1,
  "project": …, "components": [{ "name", "level", "design": "n_…", "files",
  "hash" }], "screens": [{ "name", "design", "route", "files", "hash",
  "links": [{ "node": "n_…", "to": "/route" }] }], "files": { path: sha256 },
  "findings": [{ "node"?, "code", "message" }] }`. The links are the screen's
  navigate-on-click reactions, for `flows.spec.ts`. Finding codes are the
  `fanta_codegen` constants (`paint.rasterized`, `a11y.contrast`, …), not
  project diagnostics.
- Story parameters: `parameters.fanta = { node: "n_…", golden: "<id>.png",
  modes?: ["<collection>--<mode>"] }`

## Alternatives

- **Hover and press by pointer simulation in the golden test.** Fragile
  timing; explicit props render the same classes deterministically.
- **Commit the generated sample.** Large and platform-dependent goldens; the
  flow script regenerates it instead.
- **Only a Tailwind 4 `@theme`.** NativeWind 4 cannot read it; one Tailwind
  3-shaped theme serves both until NativeWind 5.

## Risks

- **Text metrics** differ between Skia and Chromium; tolerances may hide
  small colour changes. The difference images and spec 0010's style score
  (its T2) cover that later.
- **JavaScript tool churn**: every version is pinned in the templates and
  updated by Dependabot in generated repositories.
- **Large designs**: many variants times modes make many goldens; generation
  time grows linearly and is reported.
- **Imported `.fig` files** yield fewer props (ADR 0034 consequences).

## Verification

- A1 to A3, A8, A9: `cargo test -p fanta-codegen` (expected-output files for
  code-built fixtures, determinism) and `cargo test -p fanta-site`.
- A4 to A7, A11: `script/prove-design-flow` locally and in the `web` job.
- A10: mounted GPUI tests in the `fanta` crate.
