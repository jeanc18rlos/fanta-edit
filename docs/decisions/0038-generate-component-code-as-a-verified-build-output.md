---
status: proposed
date: 2026-11-27
decision-makers: Jean Rojas
tags: [codegen, web, mobile, testing]
---

# Generate component code as a verified build output

## Context

On 2026-11-24 the founder asked for a product step past the editor: generate
React and React Native code from the FNX source, build design systems with
atomic design, turn screens into golden renders that the generated code is
snapshot-tested against, and connect the result to Storybook and Chromatic
for visual and accessibility review, with Bit's way of shipping components
as an inspiration. On 2026-11-27 the founder made it the priority: export
real UI as React and React Native using atomic design and Tailwind, with the
theme configured automatically from the design, Chromatic connecting designs
and components, end-to-end and accessibility tests, and components that the
team's own code imports.

Nothing in Fanta emits React, React Native or Tailwind today.
[Spec 0010](../../specs/0010-measure-generated-code-against-designs/spec.md)
planned the verification half (render the design, render the code, compare),
has no task started, and lists "a code generator product" as a non-goal. This
record reverses that non-goal; spec 0010's scorer stays the measure for its
benchmark.

Fanta owns the one thing design-to-code tools lack: the renderer that drew
the design. `fanta_headless::export::export_node` already draws any node
alone, at an exact scale, on a transparent background, with its inherited
modes, so a golden render of every component variant and screen needs no new
engine API. The document model already stores what flexbox and Tailwind
need: component sets with variant axes and typed properties, auto layout,
constraints, and typed variables with modes.

## Decision

Generate the code deterministically from the loaded document, and ship it
with the evidence that it matches the design.

- A Skia-free crate, `fanta-codegen`, reads the settled `fanta_doc::Doc`, so
  it works whatever the project storage. It writes one package per target:
  React for the web and React Native with Expo, sharing one theme.
- Styling is Tailwind on the web and NativeWind on React Native. The theme is
  generated from the design's variables: a CSS custom property per token
  (named as the web export names them), a class per mode, and one Tailwind
  theme that maps class names to those properties, so a token change in the
  design is a theme change in code.
- Components are grouped by atomic level (atoms, molecules, organisms,
  templates, screens) in a folder each, with their stories and a manifest
  entry holding a content hash. Variant axes and component properties become
  typed props; an interaction axis (Hover, Pressed, Focused, Disabled) also
  becomes pseudo-class styles. Pages become screens, and prototype navigation
  becomes routes.
- The generated code has no dependency on a Fanta runtime. Files the team has
  edited since the last generation are kept and reported, never overwritten.
- The engine renders a golden PNG for every story. The package's tests open
  each story in a pinned headless browser and compare it with its golden
  under a documented tolerance, run axe on every story, and click through the
  prototype's navigation.
- Storybook is the review surface, with a story per variant. Chromatic gets
  the built Storybooks for code-against-code review; the golden comparison is
  the design-against-code check Chromatic cannot make. React Native
  components are tested through react-native-web and labelled so.

## Options considered

1. **Deterministic Rust generator with engine goldens** (chosen). Layout,
   variables and variants are interpreted by the code that renders the
   canvas, and the goldens come from that renderer, so "matches the design"
   has one meaning.
2. **A model writes the code from the project files.** Spec 0010's benchmark
   measures this. Model output varies run to run, which a build output
   cannot; the agent instead writes behaviour around the generated
   components.
3. **A TypeScript generator over an exported JSON.** A second implementation
   of layout and paint semantics, with no access to the renderer for goldens.
4. **Adopt Bit as the component platform.** Doubles what a customer must
   adopt. We take two ideas instead: one folder and one content hash per
   component, and regeneration that reports which components changed.

## Consequences

- Good: a team gets a component library, themed screens and the tests that
  keep them equal to the design, from one command.
- Good: the golden comparison turns "does the code match the design" into a
  failing test with a difference image.
- Bad: what Tailwind cannot say (angular gradients, non-CSS blend modes,
  masks beyond CSS, video and shader fills) is emitted as an engine-rendered
  image or SVG, with a finding, and is less editable.
- Bad: text rasterization differs between Skia and browsers, so the
  comparison has a tolerance and per-story difference images.
- Bad: `.fig` imports bake component properties into instance overrides and
  drop spacing and font-size bindings, so imported designs yield fewer props
  and more literal values until the importer and the model improve.
- Bad: generated code people do not want to keep is how design-to-code tools
  fail. An outside developer reviews the output before the feature is
  announced.
- Follow-up: semantic versions per component derived from the design diff,
  publishing to a registry, native screenshots for React Native, binding
  spacing and font size to variables in the model.

## Confirmation

[Spec 0019](../../specs/0019-generate-verified-react-and-react-native-components/spec.md)'s
acceptance tests in the `web` CI job (ADR 0040): generating twice gives the
same bytes; the sample design system's packages build their Storybooks and
pass their golden, accessibility and flow tests; a one-class change in code
fails the golden test and names the story.

## References

- [Spec 0019](../../specs/0019-generate-verified-react-and-react-native-components/spec.md),
  [spec 0010](../../specs/0010-measure-generated-code-against-designs/spec.md)
- [ADR 0020](0020-share-one-headless-engine-between-the-editor-and-the-cloud.md),
  [ADR 0032](0032-return-to-fnx-source-and-export-plain-web.md),
  [ADR 0040](0040-keep-the-javascript-fanta-writes-beside-the-rust.md)
- [Storybook for React Native Web](https://storybook.js.org/docs/get-started/frameworks/react-native-web-vite),
  [Chromatic](https://www.chromatic.com/docs/),
  [NativeWind](https://www.nativewind.dev/),
  [Bit](https://bit.dev/)
- Founder direction in session, 2026-11-24 and 2026-11-27
