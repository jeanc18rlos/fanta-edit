---
status: proposed
date: 2026-12-15
decision-makers: Jean Rojas
tags: [format, language, agents]
---

# Define FNX and FSS as one versioned language with one parser

## Context

On 2026-12-15 the founder asked for FNX and FSS to become a real language
that people, agents and Fanta's own models can write, as the base of a
frontend service. [0032](0032-return-to-fnx-source-and-export-plain-web.md)
returns the stored source to FNX, but the language it returns to is a
projection of the document model: each element carries the model's fields as
JSON, a component's variants are a folder each, and nothing writes FSS.

What was measured that day, on `docs/samples/auth-wizard` at `6e48788d1c`:

- In `pages/auth/page.fnx`, 19% of the bytes are node ids and 26% are
  reactions as JSON. A button with three states is seven files.
- `fanta-check` on that project gives no new finding for a misspelled
  attribute, a string where a number goes, `opacity={5}`, `visible={false}`
  or an unknown variable. An unknown enum value, an unknown element, an
  unknown component and a missing closing tag each give `load.failed` with
  no file or line field.
- The vocabulary is written by hand in at least two places: `known_fields`
  in `fanta-doc` and `fnx.d.ts`, whose node type accepts any attribute.
- `fanta-fnx` compiled to WebAssembly, with no other crate, is 147 KB
  (60 KB gzipped) and parses 5,000 elements in 25 ms in Node.

Two decisions follow from this: what the language is, and how many
implementations of it exist.

## Decision

Make FNX and FSS one language with a version, a schema and one parser, and
land it before any release that writes FNX.

- **One schema.** The elements, attributes, style properties, roles and
  value types live in one file, and the checker, the formatter's order,
  `fnx.d.ts`, the reference page, the agent guide and the decoding grammar
  are generated from it. `fanta.json` records the language version.
- **Closed vocabulary.** Anything the schema does not name is an error with
  a suggestion. A build that reads a newer version says so and leaves the
  file alone.
- **One parser.** `fanta-fnx` is the parser, formatter and checker
  everywhere. JavaScript tools get it as a WebAssembly package. Nobody
  writes a second parser.
- **Everything is the same tree.** An interface, its stories, an edit to it
  and the schema are all FNX elements: a tag, attributes and children, with
  a JSON form `[tag, attributes, children]` that converts both ways without
  loss. A tool that can read one can read all.
- **No evaluation.** The language has references, repetition over a list
  and presence tests. It has no expressions, no arithmetic and no scripts.
- **Style in FSS.** FSS holds style, states and variants, with CSS names
  wherever CSS has the concept. Structure and meaning stay in FNX.

## Options considered

1. **One schema, one Rust parser, WebAssembly for JavaScript** (chosen).
   One behaviour in the app, the cloud, the CLI and Storybook. The measured
   size is small enough for a browser.
2. **Keep FNX as the model's projection and only add lints.** Nothing to
   migrate. It loses because the noise is in the notation: ids, JSON
   reactions and a folder per variant stay, and they are what a model has to
   read and write.
3. **A JavaScript parser beside the Rust one.** Easier for web contributors.
   It loses because `parse.rs` and `source.rs` already drifted once inside
   one crate, and a page validated and then failed to open (#176).
4. **Use TSX and React as the source.** Every model knows it. It loses
   because a design must be read without running it, and the canvas cannot
   write arbitrary code back.
5. **Let the schema be open, as JSON is.** Forward compatible for free. It
   loses because a typo then looks like success, which is today's defect.

## Consequences

- Good: agents get short files, names instead of ids, and errors they can
  act on. Training data has one correct spelling.
- Good: Storybook, a web editor and third parties use the same parser.
- Bad: this is one more change to the stored format after 0032 called its
  own the last one before the first users. It holds only if it lands before
  a release writes FNX.
- Bad: the canvas must write states and variants as FSS rules, and decide
  when two variants differ in structure and need separate trees.
- Bad: a closed vocabulary needs a version bump for each addition.
- Follow-up: [spec 0017](../../specs/0017-make-fnx-and-fss-one-language-that-agents/spec.md).
  It reverses two lines of spec 0015: the non-goal on the grammar, and the
  draft answer to its Q4 on `.fss`.

## Confirmation

A test fails when a generated file does not match the schema. The round-trip
suite runs every corpus file through text, tree, JSON and back. A test fails
when a crate or package other than `fanta-fnx` parses `.fnx` or `.fss`.

## References

- [Spec 0017](../../specs/0017-make-fnx-and-fss-one-language-that-agents/spec.md),
  [spec 0015](../../specs/0015-return-to-fnx-source-with-linked-images-and/spec.md)
- [0004](0004-store-designs-as-project-folders-of-fnx-source.md),
  [0032](0032-return-to-fnx-source-and-export-plain-web.md)
