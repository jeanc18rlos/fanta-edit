---
status: draft
date: 2026-12-15
owner: Jean Rojas
decisions: [0032, 0036, 0037]
---

# Make FNX and FSS one language that agents can write

## Problem

The founder wants Fanta to be a frontend service: a customer asks for an
interface, an agent writes it, the design makes sense by itself, and their
code, Storybook, CI and own agents use it (2026-12-15). The language is the
base of that, and today it is a dump of the document model.

| What was measured on 2026-12-15 | Result |
| --- | --- |
| Bytes of `docs/samples/auth-wizard/pages/auth/page.fnx` that are node ids | 19% |
| The same, for reactions as JSON | 26% |
| Files for a button with three states | 7 |
| Common authoring mistakes, of 9 tried, that `fanta-check` does not report | 5 |
| Mistakes it reports with the file and line in their fields | 0 |
| Accessible roles, names or alternative text the language can hold | none |

**The notation below was tried on models that had never seen it.** Each got
a one-page guide and the same task: a pricing card with stories, a sign-in
form, a text field and an orders screen. No examples beyond a button, no
validator, one attempt.

| Round | Model | Files | Elements | Errors at the first attempt |
| --- | --- | --- | --- | --- |
| 1 | Claude Sonnet | 9 | 77 | 1: a reference to a prop it had not declared |
| 1 | Claude Haiku | 9 | 65 | 0 |
| 2, guide corrected, harder task | Claude Haiku | 9 | 72 | 0 |

The files were parsed by `fanta-fnx` as it is on `main`, compiled to
WebAssembly, and checked by a throwaway validator that also caught each of
seven mistakes put in on purpose. Three runs are a sign, not a benchmark:
A8 is the real test. The guide is [`guide.md`](guide.md).

Their trouble in round 1 was what the language could not say, and both named
the same gaps: a field the user types in, showing something when a list is
empty, the values a form sends, and the parts of a table. Their files showed
one more: `price="$29"` looked like a reference.

Round 2 had no errors, and reading and drawing its files showed what a
validator of syntax misses. The model drew a button by hand although the
project had one, left a link with no target, and used a checkbox for a
choice between two roles because it had no list of options. This spec
answers all of these.

## Goals

- A person or a model that has read one page writes a valid component.
- A file says what the interface is and means: names, roles, states, lists
  and fields, not only where the boxes are.
- Every mistake has a place, a permanent code and, where one exists, a fix a
  tool can apply.
- One change in the design is one small change in one file.
- JavaScript tools read and write the language with the same parser the app
  uses.
- A customer's agent goes from a request to a checked interface in their own
  stack without opening the app.

## Non-goals

- Business logic, data fetching, authentication and databases. A component
  declares the data it takes and the events it raises. The customer's code,
  or another agent, supplies the rest. This is the line between Fanta and
  tools that build whole applications.
- Expressions, arithmetic, conditions with operators, or scripts.
- Training a model. This spec produces the data a training run would need.
- Publishing the React code generator, which has its own spec in
  [#266](https://github.com/jeanc18rlos/fanta-edit/pull/266).
- Decks, books and motion
  ([spec 0016](../0016-hold-many-kinds-of-document-in-one-project/spec.md)).
- Using Bit as the store
  ([ADR 0037](../../docs/decisions/0037-copy-bit-s-component-model-and-export-to.md)).

## The language by example

```tsx
import { Button } from "../button/button.fnx";
import { Icon } from "../icon/icon.fnx";
import "./price-card.fss";

<Component name="PriceCard">
  <Prop name="plan" type="text" default="Pro" />
  <Prop name="price" type="text" default="$29" />
  <Prop name="features" type="list" default={[{"text": "Unlimited projects"}]} />
  <Prop name="recommended" type="bool" default={false} />
  <Event name="choose" />

  <Frame name="root">
    <Text name="plan" role="heading" level={3} content="$plan" />
    <Text name="price" content="$price" />
    <Frame name="features" role="list" when="$features">
      <Frame name="feature" role="listitem" each="$features">
        <Icon name="check" glyph="check" />
        <Text name="feature-text" content="$item.text" />
      </Frame>
    </Frame>
    <Button name="choose" label="Choose plan" on_press="choose" />
  </Frame>
</Component>
```

```css
.root {
  layout: column;
  gap: 16;
  padding: 24;
  border: 1 $color/line;
  border-radius: $radius/lg;
  background: $color/surface;
}
.root[recommended=true] { border: 2 $color/action; }
.plan, .price { typography: $type/title; color: $color/text; }
.feature { layout: row; gap: 8; align: center; }
```

A form and a screen add three ideas, a field, an empty case and a link:

```tsx
<Frame name="form" role="form" on_submit="invite">
  <Input name="email" type="email" label="Email" placeholder="ana@acme.com" />
  <Input name="role" type="select" label="Role" options={["viewer", "editor"]} />
  <Button name="send" label="Send invite" on_press="submit" />
</Frame>
<Text name="empty" unless="$members" content="No members yet" />
<Text name="billing" role="link" to="/billing" content="See billing" />
```

## Requirements

The language:

- **R1.** The elements, attributes, style properties, roles and value types
  must be defined in one schema file, written in FNX. The checker's
  vocabulary, `fnx.d.ts`, the reference page, the agent guide and a grammar
  for constrained decoding are generated from it.
- **R2.** `fanta.json` must record the language version. A project of a
  newer version opens as read-only with a finding.
- **R3.** There must be one parser, formatter and checker, in `fanta-fnx`,
  and an npm package that is its WebAssembly build. A file and its JSON form
  `[tag, attributes, children]` must convert both ways without loss.
- **R4.** A component must hold its props, its events and one tree, in one
  file. Its states and the variants that share that tree must be rules in
  its `.fss` file. A variant with another tree gets its own file.
- **R5.** Every element must have a name, unique in its file. A name is how
  FSS, stories, edits, comments and tests address it. There is no class
  attribute.
- **R6.** A component must be used as an element with its name, after an
  import. Its props are the element's attributes.
- **R7.** A string that starts with `$` and a letter must be a reference: to
  a prop, or to the item inside an `each`. `$` before a digit is text, and
  `$$` writes a dollar sign before a letter. In FSS, `$group/name` is a
  token.
- **R8.** The language must cover: a field the user fills (`Input`), a list
  (`each`), an element shown when a value is present or absent (`when`,
  `unless`), a link (`to`), an event (`on_press`, `on_change`,
  `on_submit`), and the place for a caller's children (`Slot`). An `Input`
  draws its label. A form's event carries the value of each field by name,
  and `on_press="submit"` inside a form raises it.
- **R9.** Node ids must stay out of the source, in the generated sidecar.
- **R10.** Elements must be able to carry a role, an accessible name, a
  heading level and, for images, alternative text. The checker must report
  an interactive element with no accessible name, a link with no target, an
  image with no alternative text and text below the WCAG AA contrast.
- **R11.** Anything the schema does not name must be an error with the
  nearest valid name. A colour written as a literal must be a warning that
  names the nearest token. Drawing by hand what a component of the project
  already is, such as an element with the role of a button, must be a
  warning that names the component.

Tools:

- **R12.** Every finding must carry the file, line and column, and a `fix`
  where there is one right answer. `fanta check --fix` applies those and
  `fanta fmt` writes the one canonical form. Formatting twice changes
  nothing.
- **R13.** Dependencies must be read from imports and token references. A
  cycle is an error. A command lists what a change affects, and tests can
  run on that list alone.
- **R14.** Stories must be FNX files. Each story is an example in the docs,
  a render compared with its golden, and, when it has steps, an interaction
  test.
- **R15.** Tokens must be stored as Design Tokens Community Group 2025.10
  files, with its resolver file for modes.

The service:

- **R16.** An agent must be able to ask, for a project and the registries it
  uses, which components, tokens and patterns exist, and get their
  interfaces (props, events, values, one example) and not their bodies.
- **R17.** One request must be able to return the source, the renders, the
  findings and the generated React package, through the same steps a local
  agent runs. A result with errors is never returned as finished.
- **R18.** The agent guide must fit in 1,500 tokens, the vocabulary
  included.

## Acceptance criteria

- **A1 (R1).** Adding a property to the schema changes the checker, the type
  definitions, the reference, the guide and the grammar with no other edit.
  A test fails when one of them is stale.
- **A2 (R3).** Every corpus file is the same after text → tree → JSON → tree
  → text, in Rust and in the npm package, byte for byte.
- **A3 (R4, R9).** The sample's Button becomes `button.fnx`, `button.fss`
  and its sidecar, with no id in the first two, and renders the same pixels
  in its three states.
- **A4 (R11, R12).** The nine mistakes measured above each give one finding
  with file, line, column and a code of their own. The ones with one right
  answer are fixed by `--fix`.
- **A5 (R3).** The npm package parses, formats and checks the sample in Node
  and in a browser, and is under 250 KB gzipped.
- **A6 (R4, R5).** In the app, changing a padding, a text and a hover colour
  changes one line each, in the file this spec says.
- **A7 (R13).** Changing the Button lists the components, pages and stories
  that use it, and nothing else. Two components that import each other give
  one error.
- **A8 (R8, R18).** The task set of this spec's experiment, plus ten
  held-out tasks, run on the smallest model Fanta offers with the guide
  alone: at least 90% of files have no error at the first attempt, and all
  of them after two rounds of `fanta check`.
- **A9 (R10, R14).** Removing a button's label fails the check. Changing one
  token fails the golden of each story that uses it, and names the token.
- **A10 (R16, R17).** Given a project with a Button and a TextField, the
  request "add an invite form" returns a component that uses both, its
  stories, a render, no errors and a React package whose tests pass.

## Open questions

- **Q1.** Does this land before or after
  [#266](https://github.com/jeanc18rlos/fanta-edit/pull/266), which
  saves today's FNX? Draft: merge that one first, since it holds the code
  generator and the loader fixes this needs, and release neither until this
  one is in.
- **Q2.** Text as an attribute (`content="Send"`) or as a child
  (`<Text>Send</Text>`)? Draft: the attribute. Both models used it without
  trouble and it keeps white space exact.
- **Q3.** Which fields does `Input` have in version 1? Draft: text, email,
  password, number, search, date, multiline, checkbox, select and radio. A
  file field waits for a request.
- **Q4.** Screens for more than one width: one page with rules per width, or
  one page per width? Draft: rules, `@width >= 768 { … }`, in version 1.1,
  after the one-tree form has been used.
- **Q5.** Is the language public from version 1? Draft: yes. The checker is
  already Apache-2.0 and spec 0009 planned to publish it.
- **Q6.** Where does the hosted request of R17 stop in its first version: a
  package, or a pull request in the customer's repository? Draft: a pull
  request, which the cloud worker can already open.

## Changes after acceptance

- None.
