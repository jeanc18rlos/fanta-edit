# fanta-format rules

The on-disk project format: reading, writing, three-way merge and the editing session that reconciles disk and memory. FNX printing and parsing rules live in `crates/fanta-fnx/AGENTS.md`.

PR numbers point at the change that found each trap (`gh pr view <n>`).

## Output and identity

- Written bytes are a pure function of the document (the byte-determinism contract). Never depend on `HashMap` or `serde_json::Map` iteration order: stage `source-order` runs this crate with `serde_json/preserve_order` enabled, and feature unification can enable it in any build.
- Persisted ids are bare ULIDs; file and directory names use the prefixed `Display` form. Convert with `json_key`/`id_from_key`, never `to_string()`/`FromStr` (see the root rules). (#85, #102, #110, #128)
- Never derive a design's directory from its id: page and component directories are name slugs. Use `locate_page_source`, `locate_master_source` and `page_scope_of_source`.
- Classify project paths by file name, never by folder name: a slug can be any word, so a variant named "Nodes" lives in `nodes/`, the per-node folder's name. Misclassified files made a journal that every later open refused. (#176)
- Save ownership is the nearest ancestor-or-self registered component root, otherwise the page. When projecting one artifact from the shared scene, exclude descendant component roots owned by another artifact: geometric containment is not ownership. (#86)
- Never reformat `.fnx` or managed project JSON with another formatter. The engine printer is the canonical form, and a second formatter makes every open and save rewrite the file.

## Saving and reconciliation

- Saved geometry is authoritative. Explicit zero coordinates are complete geometry, and only values omitted from the decoded source (before node defaults apply) count as missing. The page root's omitted size is deliberate. Apply the same rule on cold reads and scoped materialization. (#51)
- Reuse a source aggregate hash only together with the exact per-file digests and filename order that produced it. The reconciliation base can lag behind disk during a conflict. (#53)
- `merge_docs` is an undo barrier and drops history on purpose: undo across a merge would revert the other side's edits. Do not carry history through a merge.
- Geometry signatures stored in project data use the source format's numeric normalization and stable object ordering. Otherwise a save, or a change in serde feature unification, invalidates preserved imported artwork. (#41)
- Move owned JSON fragments as `Value::Object`/`Value::Array`. `json!` serializes its arguments by reference and copies large geometry. (#126)
- Validate a transaction plan before moving it into `.fanta-transaction`. Recovery replays the journal on every open and refuses one it cannot validate, so an invalid plan in place makes the project unopenable. (#176)

## Diagnostics

- `SourceDiagnostic` and its codes live in `src/project/diagnostic.rs`, not under `session`: `session` is gated on `native` and the wasm engine reads projects without it. A new code needs a row in `docs/fanta/project-schema.md`; a test compares the two. (#207)
- `fanta-worker`'s response and `fanta-wasm-engine`'s `inspect` state forward findings as strings on purpose. Sending records there changes the cloud contract and the web canvas. (#207)

- `check_project` compares disk with a projection made without a renderer, which draws fewer nodes than the editor's save. Only report what the projection has and disk lacks; the reverse flags every node the renderer drew. (#208)
- The writer never puts `style` on a node's own element (only on `data-virtual` and mask elements), which is how the loader tells a hand-added one. If the writer starts to, the loader reports every such node. (#208)
- Under `src/project`, read a tag's attributes through `first_attributes` (in `web_read.rs`, `pub(super)`: widen it rather than copy it if a reader outside `project` needs one), never quick-xml's `.attributes()`: its duplicate check compares every pair of names, so one tag with very many attributes stalls the load (RUSTSEC-2026-0194, present in the locked quick-xml 0.38). (#235)
- A design the load left out is absent from the `Doc`, so to the writer its files look stale. Never remove a managed file without the check in `sync_project_files` that keeps folders that do not parse, and never rely on the caller's findings alone: the editor replaces its session, and with it `open_warnings`, after an outside change. (#209)
- Read media and font files a project supplies through `TreeSource::read_contained` or the same canonical-path check, never `TreeSource::read` or `std::fs::read`: exports copy their bytes out, a project from someone else can carry symlinks, and the asset store once followed one into a published site. A refused store file is reported as `asset.damaged`, which is what makes a save keep it.
- `unparsable_designs` only counts the files a design cannot be read without. A damaged `.ids.json` sidecar of an FNX project is rebuilt on load and must not make its design unavailable. (#209)
- `tests/corpus` is generated by the ignored `regenerate_corpus` test and its ids change on every run. To add a case, regenerate, then check the diff touches every case the same way. (#208)

## Snapshots

- `project/history.rs` runs git against `.fanta/history.git` only. Build every command through `History::git`, which sets `GIT_DIR` and `GIT_WORK_TREE` and shuts out the user's configuration; a bare `Command::new("git")` in the project directory acts on the user's repository. (#210)
- `.fanta/history.git` arrives with the project folder, so it is input from whoever supplied the project: its config, attributes, hooks, links and redirect files can make git run programs. `History::git` rewrites or refuses them before every command (`secure_store`); never add a git call that skips it, read a setting back from that config, or tell an agent to run git against that directory. (#234)
- New code that walks a whole project directory must skip `.fanta`, or it reads git objects as project files. Code that reads the named directories (`doc`, `pages`, `components`, `assets`) never reaches it. (#210)

- After changing the save path or the snapshot store, run all of `cargo test --locked -p fig_viewer --lib`, not a filter: the store's binary files land in every project a test saves, and a serialization test far from the save code was the one that broke. (#215)
- Take the after-save snapshot only when everything the save writes is on disk, the editor's thumbnail included. `before_save` treats any difference from the newest snapshot as an outside change, so a file written after `after_save` makes every later save record one. (#211)

## Runtime bundles

- `src/runtime.rs` is the source compiler (`SourceBundle::compile`); the bundle format and `RuntimeProgram` live in `crates/fanta-bundle`, which must stay parser-free. `fanta-runtime`, the WebAssembly player, depends on `fanta-bundle` and never on this crate or `fanta-fnx`: the `fanta-runtime` workflow fails if either appears in its normal dependency tree. Sources are compiled by the `fanta-compile` binary in `crates/fanta-site`, and runtime tests compile fixtures through a dev-dependency.

## Seeded project guide

- `AGENTS_MD` in `src/project/layout.rs` is written into every project. Only the exact previous seed is upgraded, so when you change `AGENTS_MD`, add the SHA-256 of the text you are replacing to `previous_seeds` in `seed_agents_md`. Otherwise existing projects keep the old guide, because any other content counts as user-customized. See `crates/design_surface/AGENTS.md` for the other places agent guidance lives.

## Tests

- When changing scene-to-FNX save projections, test a structural edit in the same artifact that carries authored source-only fields and comments, including Undo/Redo and reopen. Preserving an untouched artifact proves nothing about the edited one. (#87)
