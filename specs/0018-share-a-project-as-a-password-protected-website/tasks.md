# Tasks: Share a project as a password-protected website

One task per pull request, in order. Each task says what it changes, which
requirements it serves and how it is verified. Tick it and link the pull
request when it merges.

- [ ] **T1.** Playable site: move the viewer into `fanta-site`, add
  `mountPrototype` and the `play/` page with flow, restart, back and clip
  controls, reserve the slug, validate flow starts, accessible labels
  (R1, R2, R7, R8). Verify: A1, A2, A7; `cargo test -p fanta-site`.
- [ ] **T2.** Basic auth: `--basic-auth`, `public/` layout, the shared check,
  the three host adapters, `serve.mjs` and the generated README (R3 to R5).
  Verify: A3, A4, A5; `node --test` added to `script/gate`.
- [ ] **T3.** Export Website in the app, through the `fanta` crate, into
  `exports/website/` (R6). Verify: A6, `script/check-ui-feedback`,
  `script/architecture verify`.
- [ ] **T4.** Docs: `docs/fanta/website-export.md` (play page, basic auth,
  hosts, preview), the runtime package name, capabilities and release
  notes. Verify: `script/gate`.
