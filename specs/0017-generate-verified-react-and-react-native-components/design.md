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
pin on a frame becomes its mode class. NativeWind reads the variables from
its own input stylesheet, so the native package gets them again in a
generated `native/global.css` (see React Native).

### Generated workspace

```
<out>/
  package.json            npm workspaces: the generated packages; scripts test, storybook
  package-lock.json       the dependency tree of both packages, a template too;
                          `npm ci` installs it with one package missing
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
  native/                 Expo SDK 58, NativeWind 4, expo-router,
                          react-native-svg, Storybook on react-native-web
    package.json          `<project slug>-native`, exact versions, main
                          expo-router/entry, exports src/index.ts
    app.json babel.config.js metro.config.js tailwind.config.js
    postcss.config.js nativewind-env.d.ts tsconfig.json
    global.css            the @tailwind directives and the theme's variables
    app/_layout.tsx       a Stack without headers
    app/{index.tsx,<route>.tsx}  one Expo Router route per screen
    src/components/..., src/screens/..., src/index.ts, src/assets/
    src/lib/{cn.ts,golden-frame.tsx,svg.ts}
    .storybook/{main.ts,preview.tsx}
    tests/{golden,a11y}.spec.ts tests/stories.json playwright.config.ts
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

The native package runs `golden.spec.ts` and `a11y.spec.ts` against its own
Storybook (port 6107) with the same goldens and a copy of `stories.json`,
in a Playwright project named `react-native-web` and a describe block "React
Native in a browser (react-native-web)", so every result says it is a
browser rendering. Its tolerance was calibrated apart from the web's on the
sample (macOS, Chromium 159): react-native-web draws the web's classes but
strokes as borders, and the differences measured the same (22 pixels on the
badge, 96 on the worst screen and 57 on the worst bordered story at
threshold 0.1), so the budget is the web's. Changing the primary
button's fill class in the native Button fails six stories (3,025 to 3,115
pixels), named and with difference images. Its `npm test` is
`tsc --noEmit && expo export --platform web`, then the Storybook build and
Playwright.

### React Native

Same IR, built once per target: on React Native what NativeWind cannot draw
on a device takes another form. Elements map to `View`, `Text` (all text
inside `Text`, styled runs as nested `Text`), `Pressable` with
`role="button"` for buttons, `Image` with `resizeMode` (and `role="img"`
and `aria-label` when it has alternative text), `ImageBackground` for an
image fill, and react-native-svg's `Svg` and `Path` through
`src/lib/svg.ts`, which registers `Svg` with NativeWind's `cssInterop` so
its classes size it and its text color reaches `currentColor`.
`data-fanta-id` becomes `testID` (`data-testid` in a browser). A
navigate-on-click reaction becomes `onPress={() => router.push(route)}`
from `expo-router` where the element takes a press (a pressable, text, an
SVG, a component whose root is a button); elsewhere it is left out with a
finding. A component or screen named like a React Native element keeps its
name, and the element is imported as `Native<Name>`. Classes are the web's,
except that every view is a flex column: a row says `flex-row`, no class
sets `display`, and images take their fit as `resizeMode`. Each screen is an
Expo Router route, `app/index.tsx` for the start screen and
`app/<route>.tsx` for the others (`index` is reserved among route slugs).

Paint a device would not draw from the web's classes takes React Native's
own forms. A stroke is a border (`border-[1px] border-theme-border`, so a
bound color still follows the mode classes), not a box-shadow ring, which
NativeWind cannot map: a border takes layout space the canvas's stroke does
not, so the padding gives up its width and absolutely positioned children
are placed inside it. Only the top stroke is drawn, and a centered or
outside one is drawn inside; both with a finding, as is a border wider than
the padding. A shadow list NativeWind maps onto a device, one outer shadow
without spread, stays a class, so pseudo-class variants change it. Any
other list, and a gradient or a fill stack over its background color, is a
`boxShadow` or `backgroundImage` style prop, which React Native draws from
the CSS text on the New Architecture (0.76 and later; the only architecture
since 0.82) and react-native-web passes to the browser. Shadow colors and
gradient stops are never variables, so no class needs to resolve them; a
fill bound to a variable over another fill draws the color the design
stores, with a finding. A style prop has no pseudo-class form, so
interaction states that differ in one get the approximation finding.

Fallbacks, with findings that start "On React Native": a grid is a column
of rows, one per row track, and each row holding a child has a box per
column track, sized as the track sizes it, with the cell's child aligned in
it, so empty cells and rows keep their space. Cells are the engine's
(`grid_cells`, auto-placed children included), and the boxes carry no
`testID`. Spans, auto-sized columns over several rows and children sharing
a cell are approximated. A blend mode and a layer blur or filter,
which composite the subtree, are the engine's image of the subtree, in the
box the canvas gives it. Every link, button and component property inside
that image is listed as lost, and a button drawn so is named by the text it
shows. Inside an instance written out in place the engine would draw the
master, without the instance's overrides, so there the classes stay, with
a finding on the instance. A background blur is drawn in a browser only:
React Native has no form for it, and the engine's image of the layer alone
holds no backdrop either. Masks are images on both targets.

`native/global.css` holds the `@tailwind` directives and the theme's
variables, `:root` and one class per mode, as in `tokens.css`. Checked
against NativeWind 4.2.7's compiler (react-native-css-interop 0.2.7, on an
iOS bundle of the sample): variables on `:root` and on class selectors
compile, a class's variables apply to its subtree, and `hover:`, `active:`,
`disabled:` and `group-` variants compile. A variable resolves to its bare
value, so typography line heights are `em` there (`1.5em`, the same in a
browser) where `tokens.css` has a unitless `1.5`. On a device NativeWind
drops `w-fit`, `h-fit` and `whitespace-nowrap`, with a development warning,
and the view sizes to its content, as hugging does: every flex container
gets its `items-*` and every stretched child its `self-*` or fill, so no
parent stretches a hugging child. What differs is hugging text in a parent
too narrow for it, which wraps on a device and overflows on the canvas.
The font faces stay in `tokens.css`, which the native Storybook
imports: Metro does not load the files a CSS `url()` names, so the Expo app
draws text in the platform font until its fonts are embedded.

Stories run in Storybook's react-native-web framework
(`@storybook/react-native-web-vite`, `jsxImportSource: "nativewind"`,
PostCSS running Tailwind 3 over `global.css`), so the golden and
accessibility tests and Chromatic work as on the web. Both Storybooks have
the same story ids, so each uploads to its own Chromatic project: the web
one with `CHROMATIC_PROJECT_TOKEN` and the native one with its own secret,
`CHROMATIC_NATIVE_PROJECT_TOKEN`. An upload without its token is skipped,
and without either token every Chromatic step is.

Versions (`npx expo install --check` passes): Expo 58.1.0 with React Native
0.88.1 and React 19.3.0, which the web package now pins too so the
workspace has one React; expo-router 58.0.33; NativeWind 4.2.7 with
Tailwind 3.4.19 and tailwind-merge 2.6.2, the line for Tailwind 3;
react-native-svg 15.16.0 with @react-native/assets-registry 0.88.1, which
its web build imports and React Native 0.88 no longer brings; Reanimated
4.7.1 and Worklets 0.13.0 for NativeWind; TypeScript 6.0.3, the version
Expo 58 expects (Storybook's Vite plugin gets its TypeScript 5 peer nested);
Storybook 10.6.9, Playwright 1.65.1 and @axe-core/playwright 4.14.1.

### CLI

`fanta-codegen <project> <out> [--target web|native|all] [--offline]
[--font-dir <dir>] [--substitute FAMILY=REPLACEMENT]` in `crates/fanta-site`
(`--target` defaults to `all`; the font flags are `fanta-site`'s):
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
   Each package's `stories.json` takes each golden's size and the node's
   offset in it, and the manifest hashes every file, goldens and fonts
   included.
4. Resolve the faces the text uses with `FontLibrary` and `requested_faces`:
   bundled faces, `--font-dir` files and open-licensed downloads, as a
   shared website embeds them. `--offline` keeps the downloads out, so a
   family no local or bundled face has renders with a bundled substitute.
   The project's own `fonts/` (spec 0015 R9) is not read unless it is passed
   with `--font-dir`. Pass the faces to `generate` as `Options::fonts`.

`fanta_site::code::export_code(&HeadlessDocument, project, out, targets,
&SiteOptions)` runs the same steps on a document already in memory.

### App

`ExportCode` and `ExportWebsite` (spec 0016) live in `fanta_actions::fanta`
and the Design menu, handled in the `fanta` crate because `fig_viewer` may
not depend on hosts. Export Code clones the open document and assets,
generates both targets in the background into `<project>/exports/code/`,
shows a notice, and offers "Open in Terminal", which calls
`Workspace::spawn_in_terminal` in the export folder.

The terminal: `TerminalPanel::load` returns to `initialize_panels` under
`not(feature = "mac_app_store")`; View › Terminal; `terminal_panel` and
`workspace::NewTerminal` leave the palette's hidden list; macOS
`` ctrl-` `` binds `terminal_panel::Toggle` again; the dead "Spawn Task"
item leaves the terminal's "+" menu.

### The proof

`script/prove-design-flow` builds the two CLIs, generates the sample design
system (`docs/samples/design-system`, an FNX project with light and dark
tokens, text styles, atoms, a molecule, an organism, two screens and the
navigation between them) for both targets, installs with frozen lockfiles,
then runs each package's `npm test`: the web's builds the screens and
Storybook and runs the golden, accessibility and flow tests; the native
one's typechecks, exports the Expo app for the web (the script checks
`native/dist/index.html`), builds its Storybook and runs the golden and
accessibility tests. The `web` job in Check runs it on Ubuntu.
`crates/fanta-site/examples/design_system_sample.rs` writes the sample with
layout solved by the engine's text shaper, as the editor saves it. The
lockfile is a template like the manifests it locks
(`crates/fanta-codegen/assets/package-lock.json`), so the script, the
generated workspace's CI and its team install the same packages with
`npm ci`; a `fanta-codegen` test checks it against the pinned versions.

## Interfaces and data

- `fanta_codegen::generate(&Doc, &BTreeMap<AssetId, Vec<u8>>, &Options, Option<&dyn WebRenderSource>) -> anyhow::Result<Generation>`
- `Options { targets, project_name, fonts }`; each target writes its
  package (`web/`, `native/`), and either alone gets a workspace that lists
  only it. Each `FontFace { family, weight, italic, file, bytes }` is
  written to `theme/fonts/<file>` and declared in `tokens.css`.
- `STORIES_FILE` (`web/tests/stories.json`) and `NATIVE_STORIES_FILE`
  (`native/tests/stories.json`) hold the same story boxes; the CLI rewrites
  both from the goldens, and both always follow the design.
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
