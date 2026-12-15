---
status: draft
date: 2026-11-27
owner: Jean Rojas
decisions: [0032, 0038, 0040]
---

# Generate verified React and React Native components

## Problem

A team that designs in Fanta rebuilds every component and screen by hand in
code, and nothing tells it when the code drifts from the design. On
2026-11-24 and 2026-11-27 the founder set the direction
([ADR 0038](../../docs/decisions/0038-generate-component-code-as-a-verified-build-output.md)):
export real UI as React and React Native, organised by atomic design and
styled with Tailwind, with a theme generated from the design; connect
designs and components through Storybook and Chromatic; test accessibility
and flows end to end; and use the engine's render of each screen as the
golden that the generated code is snapshot-tested against. The app must also
run that code, and the terminal Fanta inherited from Zed is compiled in but
was unmounted on 2026-09-08 (9f00d165c8).

Nothing in the repository emits React, React Native, Tailwind or Storybook
code (read 2026-11-27). [Spec 0010](../0010-measure-generated-code-against-designs/spec.md)
plans only the measurement; ADR 0038 reverses its "no code generator"
non-goal, and this spec's golden check is per story, beside 0010's scorer.

## Goals

- One command, or one action in the app, turns a Fanta project into a
  design-system package and screens for React on the web and for React
  Native with Expo.
- The theme is automatic: the design's variables and modes become the
  Tailwind theme on both targets.
- The package proves itself: engine goldens, visual tests against them,
  accessibility checks, flow tests, and Storybooks that Chromatic reviews.
- A team imports the generated components in its own code and regenerates
  when the design changes without losing its edits.
- The app runs it: a terminal beside the design.

## Non-goals

- Behaviour beyond the prototype's navigation: data, state management,
  forms logic.
- Native screenshots on simulators or devices; React Native is tested
  through react-native-web and labelled so.
- Publishing to npm or a registry, and versions per component derived from
  the design diff (ADR 0038 follow-up).
- New variable bindings in the model (spacing, gap, font size), and `.fig`
  importer changes that keep component property bindings.
- Shaders, CMS and no-code editors (2026-11-24 roadmap: later, if pulled by
  customers).
- The task runner (`tasks_ui`), which shows no `package.json` scripts in
  Fanta and writes `.fanta/` files that disable design-project trust.
- Spec 0010's model benchmark (its R6 to R10), which stays as written.

## Requirements

Generation:

- **R1.** `fanta-codegen <project> <out> [--target web|native|all]` writes a
  generated workspace from the loaded project, whatever its storage, into a
  directory outside the project tree (the project's git-ignored `exports/`
  counts as outside). It refuses a non-empty directory that is not a
  previous generation.
- **R2.** The output is deterministic: the same project and options give the
  same bytes, with stable ordering and no timestamps.
- **R3.** Theme: every variable becomes a CSS custom property named
  `--<collection>-<variable>` (as the web export names it), the default or
  active mode on `:root` and every other mode on a `.<collection>--<mode>`
  class; aliases stay `var()` references. One Tailwind theme (colours,
  spacing, radii, borders, opacity, font families and a font-size entry per
  typography variable) maps class names to those properties and is read by
  Tailwind on the web and NativeWind on React Native. A value bound to a
  variable emits its token class; an unbound value emits an arbitrary value.
- **R4.** Atomic levels: a component named with a level prefix (`Atoms/`,
  `Molecules/`, `Organisms/`, `Templates/`, any case, singular or plural)
  takes it; otherwise a master holding a template placeholder is a template,
  one with no component instances is an atom, one holding only atoms is a
  molecule, and any other is an organism. Top-level frames of pages become
  screens. Levels are folders and Storybook titles.
- **R5.** A component set's variant axes become typed props whose values are
  the axis values, defaulting to the default variant. An interaction axis
  (values among Default, Hover, Pressed, Focused, Disabled, or members linked
  by while-hovering and while-pressing variant swaps) also becomes
  pseudo-class styles, so a real pointer shows the variant. Text properties
  become string props, boolean properties boolean props, instance-swap
  properties slots. Every component accepts `className` and passes it to its
  root.
- **R6.** Layout: auto layout becomes flexbox or grid (direction, gap,
  padding, alignment, wrap, fixed, hug and fill sizing, min and max sizes);
  children outside auto layout are positioned absolutely inside a relative
  parent from their constraints.
- **R7.** Paint: solid fills, linear and radial gradients, strokes, corner
  radii per corner, opacity, drop and inner shadows, layer and background
  blur and CSS blend modes become Tailwind classes. Image fills copy the
  image into the package. Vector paths and boolean operations become SVG.
  What a target cannot express is drawn by the engine into an image and
  listed per node in the manifest's findings.
- **R8.** Text: content, family, size, weight, line height, letter spacing,
  alignment, decoration, case, truncation and auto-resize. The font files the
  design uses (bundled fonts, project fonts and, unless `--offline` is given,
  open-licensed downloads) are copied and declared with `@font-face`.
- **R9.** Screens compose the generated components. Prototype reactions that
  navigate between frames on click become links between routes, so flows
  can be clicked; every generated element carries `data-fanta-id` (web) or
  `testID` (React Native) with the design node id.
- **R10.** Goldens: the engine renders every story (each component variant
  and each screen) at scale 1 into `goldens/`, offline, from the same
  document the code came from.
- **R11.** Manifest: `fanta-codegen.json` lists every component and screen
  with its design id, level, files and content hash, records a hash per
  generated file, and the run reports which components were added, changed
  and removed since the previous generation.
- **R12.** A rerun overwrites a generated file only when its bytes still
  match the previous manifest; a file the team edited is kept and listed.
  Goldens and stories always follow the design. The package index exports
  every component so application code imports them.
- **R13.** Design-time accessibility: the manifest's findings list, per node,
  text whose contrast with its solid background is below WCAG AA, and touch
  targets smaller than 24 by 24 CSS pixels on the web and 44 by 44 points
  on React Native.

Verification in the package:

- **R14.** `npm test` builds Storybook and runs: golden tests that open
  every story in a pinned headless browser and compare it with its golden
  under a documented tolerance, writing a difference image for each failure;
  accessibility tests that run axe on every story and fail on serious and
  critical violations; flow tests that click the prototype's navigation on
  the web screens.
- **R15.** Storybook (React, Vite) shows one story per variant and per
  screen, with the accessibility addon; the React Native components have
  their own Storybook on react-native-web with the same tests, labelled as a
  browser rendering.
- **R16.** The React Native target is an Expo app (pinned SDK) with
  NativeWind, the theme, the components and one route per screen; `npx expo
  start` runs it and `npx expo export --platform web` builds it.
- **R17.** The generated workspace carries a CI workflow that runs R14 and
  uploads each Storybook to its own Chromatic project, since both have the
  same story ids: the web one when `CHROMATIC_PROJECT_TOKEN` is set and the
  React Native one when `CHROMATIC_NATIVE_PROJECT_TOKEN` is set. An upload
  whose token is not set is skipped.

In the app and the repository:

- **R18.** An Export Code action writes the generated workspace for the open
  project into its `exports/code/`, including unsaved edits, and reports the
  result or why it failed.
- **R19.** The terminal panel is mounted again outside the Mac App Store
  build: View › Terminal, the command palette and `` ctrl-` `` open a shell
  in the bottom dock at the project folder, and Export Code offers to open
  one in the export.
- **R20.** One script runs the whole flow on the sample design system
  (generate, install, build both Storybooks, run R14 on both, export the
  Expo web build), and the `web` CI job of ADR 0040 runs it.

## Acceptance criteria

- **A1 (R1, R2).** Generating the sample design system twice gives
  byte-identical output, and the project's `git status` stays clean.
- **A2 (R3).** The sample's tokens appear as custom properties and in the
  Tailwind theme; a component bound to a token uses its class; switching the
  dark mode class changes the rendered colours, and the dark golden of that
  story matches.
- **A3 (R4, R5).** The sample's button set becomes `components/atoms/Button`
  with a typed prop per axis and pseudo-class styles for its state axis, and
  its stories cover every variant.
- **A4 (R10, R14).** In the generated sample, `npm test` passes. Changing one
  class in a generated component makes the golden test fail, name the story
  and write a difference image.
- **A5 (R14).** Removing a button's label in the generated code makes the
  accessibility test fail and name the rule.
- **A6 (R9, R14).** The flow test clicks through the sample's navigation on
  the web screens.
- **A7 (R15, R16, R17).** Both Storybooks build, the Expo app exports for
  the web, and each Storybook's Chromatic upload is skipped without its
  token.
- **A8 (R11, R12).** Editing a generated component and regenerating keeps
  the edit, lists the file, and refreshes the goldens.
- **A9 (R13).** A seeded low-contrast text node appears in the findings.
- **A10 (R18, R19).** Mounted GPUI tests open the terminal panel from its
  action at the project folder and run Export Code into a temporary
  project's `exports/code/`.
- **A11 (R20).** The flow script passes locally and in the `web` CI job.

## Open questions

- **Q1.** The visual tolerance: A4's self-run sets it, as spec 0010's A1
  does for its scorer. Draft: per-channel threshold and a mismatch budget
  recorded in the generated Playwright configuration.
- **Q2.** Tailwind versions: a Tailwind 3-shaped theme read by Tailwind 4 on
  the web (`@config`) and by NativeWind 4 (Tailwind 3) on React Native.
  NativeWind 5 (release candidate) would let both use Tailwind 4.
- **Q3.** Should production builds keep `data-fanta-id`? Draft: yes, it is
  small and is spec 0010's mapping.
- **Q4.** Licence of generated files: the crate is Apache-2.0 (ADR 0026);
  generated files carry no licence header and belong to the team.

## Changes after acceptance

- None.
