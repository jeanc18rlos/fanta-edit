---
status: proposed
date: 2026-11-27
decision-makers: Jean Rojas
tags: [repository, web, ci]
---

# Keep the JavaScript Fanta writes beside the Rust that writes it

## Context

[ADR 0018](0018-build-the-portable-runtime-here-and-package-it-in-fanta-js.md)
put the JavaScript packages, the WebAssembly build scripts and the browser CI
in `jeanc18rlos/Fanta-JS`. Two features from the founder's 2026-11-27
direction emit JavaScript that is not package API:

- the shared website's viewer, whose HTML `fanta-site` writes and whose
  script lives in Fanta-JS today, so one feature changes two repositories and
  an older `--runtime` folder silently mismatches the page
  ([spec 0018](../../specs/0018-share-a-project-as-a-password-protected-website/spec.md));
- the generated component packages (React, React Native, Storybook,
  Playwright, Chromatic and Expo configuration) that
  [spec 0019](../../specs/0019-generate-verified-react-and-react-native-components/spec.md)
  writes from Rust.

`fanta-format` already ships JavaScript this way: `assets/web/viewer.js` is
`include_str!`'d by the Rust that writes the page. No workflow in this
repository runs Node today, so nothing would catch a broken template.

## Decision

JavaScript that a fanta-edit crate writes into an output lives in that crate
as an asset, and is tested in this repository's CI.

- The site viewer moves into `crates/fanta-site`; the code generator's
  templates live in its crate.
- The `fanta-runtime` and `fanta-sdk` npm packages, the WebAssembly build and
  their browser CI stay in Fanta-JS, as ADR 0018 decided.
- Check gains a `web` job (Ubuntu, pinned Node 22, frozen lockfiles) that
  runs the hosting adapters' tests and generates the sample design system
  and runs its build, golden, accessibility and flow tests. `gate` depends
  on it, and it is skipped when no JavaScript asset or generator changed.
- Chromatic uploads run in their own workflow on `pull_request`, never
  `pull_request_target`, and only when a project token is set: the web
  Storybook with `CHROMATIC_PROJECT_TOKEN` and the React Native one with
  `CHROMATIC_NATIVE_PROJECT_TOKEN`, as two Chromatic projects, because their
  story ids collide.

## Options considered

1. **Assets in the writing crate, tested here** (chosen). The HTML, the
   script and the Rust that writes them change in one commit and one review.
2. **Everything JavaScript in Fanta-JS.** Keeps one rule, but every change to
   a page or a template needs a Fanta-JS release pinned before fanta-edit can
   use it.
3. **Templates in a separate npm package the generator downloads.** Adds a
   network fetch and a version skew to every generation.

## Consequences

- Good: a feature that writes JavaScript ships as one change, with tests.
- Bad: fanta-edit now carries Node tooling: lockfiles, a Node pin and
  Dependabot updates for them, and a CI job that installs browsers.
- Bad: npm licences are not gated by `cargo deny` or `check-licenses`.
- Follow-up: the macOS jobs still run on JavaScript-only pull requests until
  spec 0012 T2 teaches them the `changes` classification.

## Confirmation

The `web` job in `.github/workflows/check.yml`, required by `gate`; review
that a new emitted script lands beside its writer.

## References

- [ADR 0018](0018-build-the-portable-runtime-here-and-package-it-in-fanta-js.md),
  [ADR 0038](0038-generate-component-code-as-a-verified-build-output.md),
  [ADR 0039](0039-protect-shared-sites-with-http-basic-auth-at.md)
- [Spec 0018](../../specs/0018-share-a-project-as-a-password-protected-website/spec.md),
  [spec 0019](../../specs/0019-generate-verified-react-and-react-native-components/spec.md)
- Founder direction in session, 2026-11-27
