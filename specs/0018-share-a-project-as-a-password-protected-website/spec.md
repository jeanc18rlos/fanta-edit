---
status: draft
date: 2026-11-27
owner: Jean Rojas
decisions: [0032, 0039]
---

# Share a project as a password-protected website

## Problem

A person or a team designs in Fanta and needs other people to see the
design, click through its prototype and watch its motion, without installing
Fanta. On 2026-11-27 the founder set the flow: the design is saved as a
static website that uses the web runtime to show and play it, and the site
asks for a password (HTTP basic auth) before showing anything.

What exists falls short in four ways (read on 2026-11-27):

- `fanta-site` writes a runtime website, but its viewer creates the player
  with `input: "none"` and a manual clock: pages are shown, never played.
  The engine and the runtime already play reactions, flows, overlays, Smart
  Animate and clips (`fanta-runtime` `Player::command`, Fanta-JS
  `createPlayer` defaults), so this is a viewer gap, not an engine gap.
- Nothing protects the site; whoever has the URL sees the design.
  `script/serve-project` has no authentication and writes files.
- The app has no share or website action.
- The viewer script lives in the Fanta-JS checkout passed with `--runtime`,
  so the page HTML (fanta-edit) and the script that reads it (Fanta-JS)
  change in two repositories.

## Goals

- From the app or one command, a project becomes a folder any static host
  serves, listing every page and playing the prototype and the motion.
- Optionally, the folder requires a password before any file is served, on
  a laptop and on common hosts, without the password ever being written to
  disk by Fanta.

## Non-goals

- Fanta-hosted share links, accounts, per-person access or comments
  (ADR 0039 option 4).
- Editing in the shared site; the browser canvas of spec 0008 is separate.
- Deploying for the user: the export prints each host's commands, and the
  host credentials stay the user's.
- Shipping the runtime inside the app or publishing it to npm from this
  repository (see Q1).

## Requirements

- **R1.** `fanta-site` writes a website from a project into an output
  directory, never into the project tree: an index of pages, one view per
  page, and a `play/` view that runs the prototype with the runtime's
  prototype input and clock, with controls to pick a flow, restart, go back
  and play each motion clip. The viewer script ships with `fanta-site`, so
  the HTML and the script that reads it change together.
- **R2.** A flow whose start frame cannot be played fails the export, as a
  page that cannot be played does today.
- **R3.** With `--basic-auth`, the site goes to `<out>/public/` and the
  adapters of R4 and the local server of R5 go beside it, outside
  `public/`. The exporter takes no password.
- **R4.** Adapters for Vercel (Routing Middleware), Cloudflare Pages
  (Functions `_middleware`) and Netlify (Edge Functions) share one check
  that reads `FANTA_SITE_PASSWORD` from the host, answers `503` when it is
  missing, `401` with `WWW-Authenticate: Basic` when the request lacks the
  password, compares SHA-256 digests in constant time, and covers every
  path, including the runtime's files.
- **R5.** `node serve.mjs` in the export serves `public/` for a local
  preview with the same check: loopback unless told otherwise (with a
  warning that plain HTTP exposes the password), GET and HEAD only, no
  folder listings, no dot-files, nothing outside `public/`, and correct
  types for `.mjs` and `.wasm`.
- **R6.** The app has an Export Website action for the open project. It
  writes the site with the adapters into the project's git-ignored
  `exports/website/`, including unsaved edits, and tells the user where it
  went and how to set the password, or why it could not.
- **R7.** The export is deterministic: the same project and runtime give the
  same bytes.
- **R8.** The shared site is accessible: every view has a title, the page
  list is a list of links, every control has a label, and the canvas has a
  text alternative naming what it shows.

## Acceptance criteria

- **A1 (R1).** Exporting `docs/samples/auth-wizard` writes `play/index.html`
  linked from the index and from each page; a scripted browser opens it,
  clicks the first button and sees the next state.
- **A2 (R2).** A project whose flow starts at a missing frame fails the
  export and names the flow.
- **A3 (R3).** After a `--basic-auth` export with `FANTA_SITE_PASSWORD` set
  in the environment, no file contains the password; `public/` holds the
  site and nothing outside it.
- **A4 (R4).** The shared check, run under `node --test` with each host's
  request shape: `503` without a secret; `401` with no header, a wrong
  password, bad base64 or another scheme; pass-through with the right
  password, including a password with `:` and non-ASCII characters.
- **A5 (R5).** Against `node serve.mjs`: `401`, `401` and `200` for no
  credentials, a wrong password and the right one, for the index, a page
  and the runtime's WebAssembly; `404` for `/.vercel/project.json`, `../`
  and a symlink that leaves `public/`; `405` or `501` for `PUT`.
- **A6 (R6).** A mounted GPUI test dispatches Export Website on a saved
  project with a test runtime folder, then finds
  `exports/website/public/index.html` and the adapters and sees the notice.
- **A7 (R7).** Two exports with the same inputs are byte-identical.

## Open questions

- **Q1.** How does the shipped app get runtime files built from its own
  engine commit: bundled in the app (about 10 to 14 MB) or a pinned npm
  version fetched at export time? Only `fanta-runtime` 0.1.0 is on npm.
  Draft: until decided, the app reads the runtime from a folder the user
  configures, and the CLI keeps `--runtime`.
- **Q2.** May the site viewer move from Fanta-JS into `fanta-site` (R1)?
  ADR 0018 keeps JavaScript in Fanta-JS; this viewer is site UI that reads
  fanta-site's HTML, not package API. Draft: yes.
- **Q3.** One shared password per site with any username: enough? Draft:
  yes; per-person access is the hosted product's job.

## Changes after acceptance

- None.
