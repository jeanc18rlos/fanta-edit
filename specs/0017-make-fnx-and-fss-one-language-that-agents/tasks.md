# Tasks: Make FNX and FSS one language that agents can write

One task per pull request, in order. Each task says what it changes, which
requirements it serves and how it is verified. Tick it and link the pull
request when it merges.

- [ ] **T1.** The schema in FNX and what is generated from it: vocabulary,
  type definitions, reference page, agent guide, grammar (R1, R2, R18).
  Verify: A1.
- [ ] **T2.** The FNX and FSS notation in `fanta-fnx`: names, references,
  states, variants, tokens, the JSON form and the formatter (R3, R5 to R9).
  Verify: A2.
  In the app today, ahead of the rest: layout and style as plain attributes
  (`crates/fanta-fnx/src/plain.rs`) and a stylesheet beside each design, one
  rule per layer name (`crates/fanta-fnx/src/fss.rs`). Not yet: states, prop
  values in selectors, `shadow`, `columns`, `transition`, shared stylesheets
  and the JSON form. Layer names are still the display names, matched in lower
  case with dashes, and need not be unique.
- [ ] **T3.** The checker: closed vocabulary, references, accessibility,
  positions and fixes, with corpus cases (R10 to R12). Verify: A4 and the
  first half of A9.
- [ ] **T4.** The npm package from the WebAssembly build (R3). Verify: A5.
- [ ] **T5.** Compile to the document model and save back: one tree per
  component, rules for states and variants, conversion of today's projects
  (R4, R9). Verify: A3 and A6. Measure first how many imported variant sets
  share one tree.
- [ ] **T6.** Tokens as DTCG files (R15). Verify: A1's stale check and the
  import and export tests.
- [ ] **T7.** The graph, the affected list and stories as tests (R13, R14).
  Verify: A7 and the second half of A9.
- [ ] **T8.** Interfaces for agents and the hosted request (R16, R17).
  Verify: A8 and A10.
