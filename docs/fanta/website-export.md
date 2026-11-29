# Export and share a website

`fanta-site` exports a saved Fanta project as a static website that anyone can
open in a browser, without Fanta. It writes to an output folder outside the
project or under its git-ignored `exports/` (where the app's Design › Export
Website… writes), and renders with the same Rust engine as Fanta, compiled to
WebAssembly as the `fanta-runtime` package. The site has:

- an index that lists every page and links to the prototype;
- one read-only view per design page, with page navigation, pan and zoom;
- `play/`, which plays the prototype: reactions, flows, overlays, Smart
  Animate and motion clips. Its bar picks a flow, restarts it, goes back and
  plays a clip. Links open in a new tab, and only `http`, `https` and
  `mailto` links open at all.

Every view has a title, the page list is a list of links, every control has a
label and the canvas is named after what it shows. Trigger inputs and a
state-machine view are deferred.

With `--basic-auth` the site asks for a password before it serves any file;
see [Share it with a password](#share-it-with-a-password). In the app,
**Design › Export Website…** writes the same password-protected site for
the open design ([From the app](#from-the-app)).
[From design to code](design-to-code.md) puts the website in the whole flow.

## Export

Build the runtime in the separate `Fanta-JS` repository, at the same Fanta
engine commit as the exporter (Fanta-JS records it in `fanta-edit.rev`), and
pass its `packages/runtime` directory. These three files must be present:

```text
packages/runtime/
  dist/fanta-runtime.mjs
  dist/fanta_runtime_wasm.wasm
  src/index.js
```

The viewer script and style ship inside `fanta-site`, so the pages and the
script that reads them always match. The runtime files are copied from the
runtime directory at export time.

```sh
cargo run --locked -p fanta-site --bin fanta-site -- \
  "/path/to/My Design" "/path/to/site-output" \
  --runtime "/path/to/Fanta-JS/packages/runtime" \
  --offline
```

The project argument is the saved project directory containing `fanta.json`.
The exporter opens it as Fanta does, so images the design links by path are
embedded, and the loader's findings print as warnings. A file the loader
refuses is not part of the site: a refused font leaves its text to a
substitute, and an image the design shows that the loader refuses (a link out
of the project, or a file in `assets/` that links out of it) fails the export,
after the warning that names it.
The output must be empty or a previous Fanta website export. Re-exporting
replaces generated files, removes obsolete page HTML and preserves other
hosting files such as `CNAME`. Before writing anything, the exporter opens
every page and every flow's start frame in the native runtime: a flow whose
start cannot be played fails the export and names the flow. The same project
and runtime always give the same bytes.

Text faces are embedded in the runtime bundle. The project's own `fonts/`
folder comes first, read by the rules Fanta follows when it opens the project:
a linked folder, a link to a file outside the project and a file over 32 MiB
are left out. Add repeatable `--font-dir "/path/to/licensed-fonts"` arguments
for other fonts you may publish, or `--substitute "Brand Font=Source Sans 3"`
to choose a replacement. Without
`--offline`, missing open-licensed fonts may be downloaded. Otherwise unavailable
families use bundled substitutes; the export report identifies substitutions.
If no embedded face can render the text, the exporter reports the missing
glyphs instead of creating a broken page. `--title "My site"` overrides the
document title.

Upload the complete output directory to a static host. For a local preview,
serve the directory over HTTP, for example `python3 -m http.server --directory
"/path/to/site-output" 8000`. The site loads its JavaScript, WebAssembly and
bundle from the generated `fanta/` directory. Live video and audio playback are
not exported; the runtime uses their authored posters.

## Share it with a password

`--basic-auth` writes the site into `public/` and, beside it, the files that
make the host ask for a password before it serves any file from `public/`,
the runtime's WebAssembly included. This is HTTP basic auth at the host
([ADR 0035](../decisions/0035-protect-shared-sites-with-http-basic-auth-at.md)):

| File | Role |
| --- | --- |
| `site-auth.mjs` | The password check every other file runs |
| `middleware.js`, `package.json`, `vercel.json` | Vercel Routing Middleware, serving `public/` |
| `functions/_middleware.js` | Cloudflare Pages Functions middleware |
| `netlify/edge-functions/fanta-auth.js`, `netlify.toml` | A Netlify Edge Function on every path, serving `public/` |
| `serve.mjs` | A local preview server |
| `README.md` | The commands below |

The exporter takes no password, so none can be written into the files. Set it
as `FANTA_SITE_PASSWORD` where the site is served; until it is set, the site
answers `503` instead of opening. Visitors may type any user name. Everyone
shares the one password; to revoke access, change it and deploy again. Use a
long generated passphrase, for example from a password manager: nothing
limits how often someone can guess.

Run each host's commands in the output folder.

**Vercel:**

```sh
vercel link
vercel env add FANTA_SITE_PASSWORD --environment production --sensitive
vercel deploy --prod
```

**Cloudflare Pages:** Wrangler uploads `functions/` from the folder it runs
in. Uploads from the Cloudflare dashboard do not run Functions, so they cannot
protect the site.

```sh
npx wrangler pages project create my-design --production-branch main
npx wrangler pages secret put FANTA_SITE_PASSWORD --project-name my-design
npx wrangler pages deploy public --project-name my-design --branch main
```

Then set the project to fail closed: in the Cloudflare dashboard, open Workers
& Pages, select the project, go to Settings > Runtime > Fail open / closed and
choose Fail closed. On the Workers Free plan, the account's Workers and
Functions share 100,000 requests a day, and every request to the site counts,
wrong passwords included. Once they are used up, a project that fails open
serves `public/` without asking for the password until midnight UTC; one that
fails closed shows an error page instead. A paid Workers plan has no daily
limit.

**Netlify:** `read -rs` takes the passphrase without showing it.

```sh
netlify sites:create --name my-design
read -rs FANTA_SITE_PASSWORD
netlify env:set FANTA_SITE_PASSWORD "$FANTA_SITE_PASSWORD"
netlify deploy --prod
```

**This computer**, with Node.js 20 or later:

```sh
FANTA_SITE_PASSWORD='a long passphrase' node serve.mjs
```

Then open `http://127.0.0.1:8000/`; `--port` picks another port. `serve.mjs`
refuses to start without the password, serves `public/` only, answers `GET`
and `HEAD` only, lists no folders, and never serves dot-files or links that
lead out of `public/`. It listens on `127.0.0.1`. `--host` makes it reachable
from other computers, with a warning: it speaks plain HTTP, so anyone on the
network can read the password a visitor types.

GitHub Pages, a storage bucket or any host that only serves files cannot ask
for a password: whoever has the link sees the design. Netlify's `_headers`
basic auth is not used, because it needs the password in a file.

Re-exporting rewrites `public/` and the files above and keeps everything else,
such as the hosts' `.vercel/`, `.netlify/` and `.wrangler/` folders. Any other
non-empty output folder is refused: an earlier `--basic-auth` export is
recognized by `public/` beside `site-auth.mjs`, so neither an export made
without `--basic-auth` nor another project that has a `public/` folder is
overwritten. A symbolic link or a special file where the export writes or
removes a file is refused before anything is written, so a folder that came
with someone else's project cannot send the export outside it.

The adapters follow each host's documentation as read in November 2026; the
tests do not deploy them. Deploy once and check that the site asks for the
password before you share the link, and on Cloudflare Pages that the project
fails closed.

## From the app

**Design › Export Website…** exports the design open on the canvas, unsaved
edits included, as `--basic-auth` does, into the project's git-ignored
`exports/website/`. The design must be saved as a Fanta project first. Until
[spec 0016](../../specs/0016-share-a-project-as-a-password-protected-website/spec.md)
Q1 decides how the app ships the runtime, the app reads it from the folder
that `FANTA_RUNTIME_DIR` names, a built `packages/runtime` as for
`--runtime`. Fanta takes the variable from the terminal it starts in or,
opened from the Finder, from your login shell; without it the export writes
nothing and its notice names the variable. Fonts are chosen as without
`--offline`, and the notice names any substituted family. When the export
finishes, the folder is shown in the Finder and the notice says how to set
the password and preview the site with `serve.mjs`. A second export into the
folder while one runs is refused, and so is a linked `exports/` or
`exports/website/`.

## Tests

The Rust tests cover page naming, HTML escaping, font registration, native
bundle loading, flow starts, the play page, byte-identical output for the
same input, refusal to overwrite an unrelated folder, and a `--basic-auth` run with
`FANTA_SITE_PASSWORD` set that writes the password into no file. `node --test`
runs the password check through each host's adapter, starts `serve.mjs` and
drives the site viewer with a stand-in player; `script/gate` runs the three
test files. A mounted app test runs Export Website without and with
`FANTA_RUNTIME_DIR`. The runtime's browser playback is tested in the
`Fanta-JS` repository. `script/prove-share-flow --runtime <dir>` runs the
share end to end on this computer only, since CI has no runtime: it exports
both samples with `--basic-auth`, checks the password through `serve.mjs`,
and clicks through each prototype in Chromium. It warns when the runtime was
built at another engine commit than the checkout.
