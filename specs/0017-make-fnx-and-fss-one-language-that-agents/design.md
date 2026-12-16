# Design: Make FNX and FSS one language that agents can write

Draft, written with the spec so the founder can judge the whole. Nothing
here is built except the experiment it cites.

## Approach

**One schema (R1, R2).** `crates/fanta-fnx/schema.fnx` describes the
language in itself: an `<Element>` per element with its `<Attribute>`s, and
a `<Property>` per style property. `fanta-fnx` embeds it. A test
regenerates `fnx.d.ts`, the reference page, the agent guide and the decoding
grammar from it and fails when a committed copy differs. `known_fields` in
`fanta-doc` stays the document model's own list; a test maps every element
attribute and style property to a field of it.

**One parser (R3).** `parse.rs` already accepts the new notation: the
examples in the spec parse with the code on `main`. `stylesheet.rs` accepts
only `.s_<ULID>` selectors and JSON values, and gains names, states,
variants, `$token` and the CSS shorthands. A `wasm32-unknown-unknown` build
of the crate is the npm package, with four functions: `parse`, `format`,
`check` and `edit`.

**Compile, not reinterpret (R4 to R8).** The document model does not change.
A compile step in `fanta-format` turns a component into what the engine
already has:

| In the language | In `fanta-doc` |
| --- | --- |
| `<Component>` with states or `values` props | `ComponentSet`, its axes and one `ComponentDef` per combination |
| `<Prop>` of another type | `ComponentPropDef` with its bindings |
| `:hover`, `:pressed`, `:focus` | a variant member and its `update_variant` reaction |
| `$color/action` | a variable binding |
| `<Button tone="danger" />` | an `Instance` of the matching member |
| `each`, `when`, `unless` | the default list, drawn once per item; the rule itself is kept as metadata for the code generator |
| `Input` | a frame and its text, plus the field type as metadata |

Saving runs the other way. Members of a set that share one tree and differ
in style become FSS rules on one tree. Members whose trees differ are
written as `button.tone-danger.fnx` beside the main file, with the same
props. The choice depends on the trees alone, so it is deterministic.

**Ids (R9).** The `.ids.json` sidecar keeps node ids, and
`reconcile_sidecar` (`api.rs`) already matches elements to ids by tag, name
and parent. Unique names make that match exact.

**Checker (R10 to R12).** Rules are functions over the tree in `fanta-fnx`
(syntax, vocabulary, references) and over the project in `fanta-format`
(imports, tokens, contrast, cycles). The design rules that
`fanta-backend`'s `design_quality/lint.py` holds move there one by one; the
backend then calls the engine. A fix is an `<Edit>`.

**The graph (R13).** Read from imports and `$token` references when a
project loads. Nothing is stored. "Affected" is the reverse walk.

**The service (R16, R17).** Every step exists in part:

| Step | Today | Needed |
| --- | --- | --- |
| Ask | `POST /runs`, its events and approvals in `fanta-backend` | — |
| Find what exists | `get_design_system`, the registry, the pattern library | Interfaces without bodies, searched together |
| Write | the agent's file tools, `batch_design` | — |
| Check | `fanta-check`, `check_project` | The rules of this spec |
| Look | `get_screenshot`, `fanta-engine` | Render one story |
| Generate React | `fanta-codegen` in [#266](https://github.com/jeanc18rlos/fanta-edit/pull/266) | Merge it; read roles, inputs and lists |
| Prove | that branch's golden, axe and flow tests | — |
| Deliver | changesets and pull requests in the cloud worker | — |

## Interfaces and data

```text
fanta-fnx (npm, WebAssembly)
  parse(source)            → { tree } | { diagnostics }
  format(tree)             → source
  check(files)             → diagnostics
  edit(source, editSource) → source
```

A diagnostic is the record of spec 0009 with one more field, `fix`, which
holds an `<Edit>` as source text.

```tsx
<Edit file="components/button/button.fnx">
  <Set target="text" content="Send" />
  <Insert into="root" before="text"><Icon name="icon" glyph="check" /></Insert>
  <Remove target="badge" />
</Edit>
```

A project on disk:

```text
fanta.json
tokens/            color.tokens.json, theme.resolver.json   (DTCG 2025.10)
components/button/ button.fnx  button.fss  button.stories.fnx
                   button.connect.json  button.ids.json
pages/orders/      orders.fnx  orders.fss  orders.ids.json
```

## Alternatives

The choice of one language and one parser is
[ADR 0036](../../docs/decisions/0036-define-fnx-and-fss-as-one-versioned-language.md),
and the place of Bit is
[ADR 0037](../../docs/decisions/0037-copy-bit-s-component-model-and-export-to.md).
Within this design:

- **A `class` attribute, as in HTML.** Dropped after the first examples:
  every element repeated its name as its class. A rule selects the name.
- **An explicit level (`tier="block"`).** Dropped: the graph already says
  it, and `fanta-codegen` already derives atoms, molecules and organisms.
- **`{label}` for references, as JSX has.** It would need a second value
  syntax beside JSON. `$label` is a string, so the tree stays plain data.
- **Conditions with operators.** `when` and `unless` covered every case the
  two models met. An operator is the first step to a scripting language.

## Risks

- **The canvas round trip.** Drawing a variant by hand can make a tree that
  differs by one node and turn a tidy file into two. Measure it on imported
  `.fig` sets before accepting T5; if most sets differ in structure, the
  one-tree form is the exception and the notation needs another pass.
- **Combinations.** Four props with four values each are 256 members. The
  compiler creates only the members that a file uses, and the checker warns
  above a limit.
- **An unmerged branch.** This design builds on
  [#266](https://github.com/jeanc18rlos/fanta-edit/pull/266), which
  conflicts with `main`, and whose tests were not run for this spec.
- **Two notations for a while.** The reader of today's FNX stays, and the
  next save writes the new form, as web storage does.

## Verification

- A1 to A4, A6, A7: `fanta-fnx` and `fanta-format` tests, and the corpus.
- A5: the npm package's tests in Node and a browser.
- A8: an eval case set run by `script/run-unit-evals`' successor (spec 0014).
- A9, A10: the code generator's flow script.
