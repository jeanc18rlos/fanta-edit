# Design: Share a project as a password-protected website

## Approach

Everything lives in `crates/fanta-site`, so the CLI and the app call one
function, and the JavaScript ships as `include_str!` assets the way
`fanta-format` ships `assets/web/viewer.js`.

**Playable site (R1, R2).** The site viewer (`viewer.js`, `viewer.css`)
moves from Fanta-JS `packages/runtime/site/` into
`crates/fanta-site/assets/site/`. `RuntimeAssets::read` keeps reading the
runtime module, its WebAssembly and the API (`dist/fanta-runtime.mjs`,
`dist/fanta_runtime_wasm.wasm`, `src/index.js`) from `--runtime`. Beside
`mountPage`, the viewer gains `mountPrototype`, which calls
`createPlayer({program, canvas, start: null})` with the package defaults
(`input: "prototype"`, `clock: "auto"`, `fit: "contain"`) and attaches none of
`mountPage`'s pan and zoom listeners, which would fight the runtime's
pointer input. Its bar has a flow `<select>` (`program.flows`,
`player.startFlow`), Restart (`player.restart`), Back (`player.back`), a
clip `<select>` with Play (`program.clips`, `player.playClip`), and a
`role=status` line for errors; links open in a new tab with `noopener`.
`write_site` writes `play/index.html`; `play` joins `fanta` as a reserved
slug in `site_pages` and `is_slug`. `validate_pages` also creates a player
at each flow's start frame (R2).

**Basic auth (R3 to R5).** `fanta-site --basic-auth` writes the site into
`<out>/public/` and the hosting files at `<out>/`, from
`crates/fanta-site/assets/hosting/`:

| File | Host | Role |
| --- | --- | --- |
| `site-auth.mjs` | all | `check(request, password)` → `null` or a `Response` |
| `middleware.js`, `vercel.json`, `package.json` | Vercel | Routing Middleware; `outputDirectory: "public"`; pins `@vercel/functions` for `next()` |
| `functions/_middleware.js` | Cloudflare Pages | `onRequest({request, env, next})` |
| `netlify/edge-functions/fanta-auth.js`, `netlify.toml` | Netlify | `config.path = "/*"`; `publish = "public"` |
| `serve.mjs` | local | Node `http` server over `public/` |
| `README.md` | all | the deploy and preview commands |

`check` reads the `Authorization` header, decodes `Basic` credentials as
UTF-8, splits at the first `:`, and compares
`SHA-256(given password)` with `SHA-256(secret)` by OR-ing the XOR of the 32
bytes, so the time does not depend on content or length. The username is
ignored. A missing or empty secret answers `503` with
`Cache-Control: no-store`; a failure answers `401` with
`WWW-Authenticate: Basic realm="Fanta design", charset="UTF-8"`. Each
adapter is a few lines around `check`. A re-export rewrites these named
files only and keeps `.vercel`, `.netlify` and `.wrangler` link state; a
non-empty `<out>` without `public/` is refused, as `OccupiedOutput` does
today.

**App action (R6).** `ExportWebsite` joins `fanta_actions::fanta` and the
Design menu after the motion exports. The handler is registered in the
`fanta` app crate, because `fig_viewer` (desktop layer) may not depend on
`fanta-site` (hosts layer). It clones the open document and its raw assets
on the foreground thread, exports in the background with
`fanta_site::export_document` and `--basic-auth` behaviour into
`<project>/exports/website/`, which the seeded `.gitignore` already
ignores, and reports through the canvas notice: where the site went and the
`FANTA_SITE_PASSWORD` step, or "Could not export the website: …". The
runtime folder comes from the `FANTA_RUNTIME_DIR` environment variable until
Q1 is decided; without it the action fails with a notice naming the
variable.

## Interfaces and data

- CLI: `fanta-site <project> <out> --runtime <dir> [--basic-auth]`; the
  `play/` page is always written.
- `site-auth.mjs` exports `check(request, password)` and
  `authorize(headerValue, password)`; adapters pass the host's secret.
- Environment: `FANTA_SITE_PASSWORD` (hosts and `serve.mjs`),
  `FANTA_RUNTIME_DIR` (the app's runtime folder).
- `fanta_site::export_document(doc, assets, out, options)` is the app's
  entry point; `export_project` reads a project folder and calls it.

## Alternatives

- **A Python preview server in `script/`.** Only repository developers have
  it; a `serve.mjs` inside the export works for anyone with Node.
- **Extend `serve-project`.** It writes files and bridges to the app; a
  shared site must never do either.
- **`mountPrototype` in Fanta-JS.** Keeps ADR 0018's line but needs a
  Fanta-JS release before fanta-site can link the page; an older runtime
  folder would break the play page.

## Risks

- **Runtime skew.** The only runtime builds are Fanta-JS's (npm 0.1.0 and
  local builds). A bundle newer than its runtime most likely drops fields
  the runtime does not know. Q1 decides the real fix; the docs say to build
  the runtime at the exporter's commit.
- **Host conventions** come from documentation, not a deploy. Each adapter
  needs one real deploy before the feature is announced.
- **Weak passwords** can be guessed online; there is no rate limiting. The
  docs recommend a generated passphrase.

## Verification

- A1, A2, A7: `cargo test -p fanta-site`, plus a Playwright check of the
  play page in the sample flow (spec 0017's harness runs it).
- A3: a `fanta-site` test exporting with a sentinel `FANTA_SITE_PASSWORD`
  and grepping every written file.
- A4, A5: `node --test crates/fanta-site/assets/hosting/*.test.mjs`, added to
  `script/gate`.
- A6: a GPUI test in the `fanta` crate.
