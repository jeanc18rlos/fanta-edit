# From design to code

The path a person or a team follows from a design to a shared website and
to code: create or import the design, share it as a password-protected
website, export React and React Native code that tests itself against the
design, and run that code in the app's terminal. The FNX project stays the
source. The website and the code are exports, written into the project's
git-ignored `exports/` or a folder outside the project, and nothing reads
them back
([ADR 0032](../decisions/0032-return-to-fnx-source-and-export-plain-web.md),
[0038](../decisions/0038-generate-component-code-as-a-verified-build-output.md),
[0039](../decisions/0039-protect-shared-sites-with-http-basic-auth-at.md)).

These steps describe the current source, not the 1.0.0 Public Alpha build.
Mounted app tests cover the two menu actions and the terminal; no installed
build has run them yet.

## 1. Create or import the design

- **File › New Design...** creates a project in a folder you pick.
  **File › Open…** opens a Fanta project folder, or imports a `.fig` into a
  new project folder beside it (`Design.fig` becomes `Design/`) where its
  edits save. The `.fig` is never changed, and opening it again opens that
  project. Both exports need a saved project.
- A project is FNX source and JSON ([project files](project-schema.md)).
  Link an image by its path (`asset="images/photo.png"`) and drop font files
  into `fonts/`.
- The code export reads the design's structure. Variables and their modes
  become the theme. Components and component sets become code components,
  with variant axes and component properties as typed props. A name that
  starts with `Atoms/`, `Molecules/`, `Organisms/` or `Templates/` sets the
  level; otherwise the component's contents decide it. Each page's top-level
  frames become screens.
- In **Prototype** mode, add interactions and use **Set as starting point**
  for each flow; in **Motion** mode, add clips. The website plays both. In
  the code, each screen is a route, and a click that navigates to another
  frame becomes a link between routes.

## 2. Share it as a password-protected website

**Design › Export Website…** writes the design open on the canvas, unsaved
edits included, into `<project>/exports/website/`: the site in `public/`
(an index of the pages, a view per page and `play/`, which plays the
prototype and its motion) and, beside it, the files that make the host ask
for a password. Until
[spec 0018](../../specs/0018-share-a-project-as-a-password-protected-website/spec.md)
Q1 decides how the app ships the web runtime, set `FANTA_RUNTIME_DIR` to a
built `fanta-runtime` package ([which one](website-export.md#export)) in the
terminal Fanta starts from or in your login shell's profile. Without it, the
action writes nothing and says so.

From the command line, export a saved project with:

```sh
cargo run --locked -p fanta-site --bin fanta-site -- \
  "/path/to/My Design" "/path/to/site" \
  --runtime "/path/to/Fanta-JS/packages/runtime" --basic-auth
```

No exported file holds the password. Set `FANTA_SITE_PASSWORD` as a secret
of the host; until it is set, the site answers `503`. Use a long generated
passphrase.

| Host | Set the secret |
| --- | --- |
| Vercel | `vercel env add FANTA_SITE_PASSWORD --environment production --sensitive` |
| Cloudflare Pages | `npx wrangler pages secret put FANTA_SITE_PASSWORD --project-name my-design` |
| Netlify | `read -rs FANTA_SITE_PASSWORD`, then `netlify env:set FANTA_SITE_PASSWORD "$FANTA_SITE_PASSWORD"` |

The export's `README.md` and [the website guide](website-export.md#share-it-with-a-password)
give each host's deploy commands. On Cloudflare Pages, also set the project
to fail closed: in the dashboard, open Workers & Pages, select the project,
go to Settings > Runtime > Fail open / closed and choose Fail closed. On the
free plan, a project that fails open serves the site without the password
once the day's requests are used up.

To preview the site on this computer, run this in the export folder (Node.js
20 or later) and open <http://127.0.0.1:8000/>:

```sh
FANTA_SITE_PASSWORD='a long passphrase' node serve.mjs
```

## 3. Export verified code

**Design › Export Code…** writes the design open on the canvas, unsaved
edits included, into `<project>/exports/code/`: the React package for the
web and the React Native package with Expo. From the command line,
`fanta-codegen` writes a saved project's packages (`--target` is `all`
unless you pass `web` or `native`):

```sh
cargo run --locked -p fanta-site --bin fanta-codegen -- \
  "/path/to/My Design" "/path/to/code" --target all
```

`--font-dir`, `--substitute` and `--offline` choose fonts as for the
website. Without `--offline`, and always in the app, open-licensed families
the text uses may be downloaded and are copied into the code.

| In the workspace | What it holds |
| --- | --- |
| `theme/` | `tokens.css`: a custom property per variable (`--<collection>-<variable>`), the active mode (else the default) on `:root` and a `.<collection>--<mode>` class per other mode; `tailwind.theme.cjs`, which Tailwind reads on the web and NativeWind on React Native; `tokens.json`; the font files |
| `web/` | React with Vite, Tailwind 4 and Storybook |
| `native/` | An Expo app with NativeWind, one Expo Router route per screen, and Storybook on react-native-web |
| `<package>/src/components/<level>/<Name>/` | One component per folder under `atoms`, `molecules`, `organisms` or `templates`, with a story per variant and mode |
| `<package>/src/screens/` | One component per screen, linked by the prototype's navigation |
| `goldens/` | The engine's render of every story, at scale 1 |
| `fanta-codegen.json` | The manifest: each component and screen with its design node, level, files and hash, a hash per file, and the findings: contrast below WCAG AA, touch targets under 24 by 24 px on the web or 44 by 44 pt on React Native, texts set to nothing, and what the code draws differently |
| `.github/workflows/design-system.yml` | CI: the tests and, in a separate job that does not wait for them, the Chromatic uploads |

Run it from the workspace folder:

```sh
npm ci
npx playwright install chromium
npm test                             # build each package, then the golden, accessibility and flow tests
npm run storybook --workspace=web    # every component and screen
npm run dev --workspace=web          # the screens as a web app
npm run build --workspace=native     # typecheck, then the Expo app's web build in native/dist/
```

`npx expo start` in `native/` runs the Expo app on a phone or a simulator.
Application code imports the components from each package's index; the
packages are named after the project (`<project>-web`, `<project>-native`).

`npm test` runs Playwright in Chromium. The golden test compares every story
with its golden; a failure names the story and writes a difference image to
`<package>/test-results/`. The accessibility test runs axe on every story
and fails on serious and critical violations. The flow test clicks every
navigation link of the web screens.

For its CI and Chromatic, keep the workspace in a repository of its own:
`exports/` is ignored by the project's git. Generate into a new folder
outside the project and then `git init` it, since the generator refuses a
non-empty folder that holds no previous generation. Add a
`CHROMATIC_PROJECT_TOKEN` secret to upload the web Storybook and a
`CHROMATIC_NATIVE_PROJECT_TOKEN` for the React Native one; each Storybook
needs its own Chromatic project because both have the same story ids.
Without a token, the upload is skipped.

Regenerate into the same folder when the design changes. A file you edited
since the last generation is kept and listed; every other file follows the
design, and a file the design no longer produces is removed. Stories,
goldens and the manifest always follow the design.

`script/prove-design-flow` runs this section on
[the sample design system](../samples/design-system/README.md): it generates
both packages, installs them and runs both test suites.

## 4. Run it in the app's terminal

**View › Terminal**, **terminal panel: toggle** in the command palette or
`` ctrl-` `` opens a shell in the bottom dock at the project folder. After
Export Code, the notice's **Open in Terminal** opens one in `exports/code/`.
The Mac App Store build has no terminal.

## Limits

- The golden tolerance (per-pixel threshold 0.1, at most 2% of a story's
  pixels and at most 200 pixels) was calibrated on the sample on macOS with
  Chromium. Other platforms rasterize text differently, and Linux has not
  been measured.
- A site has one shared password, any user name, no per-person access and
  no limit on guesses. To revoke access, change the secret and deploy again.
- No host adapter has been deployed yet; the tests run them under Node.
  Deploy once and check that the site asks for the password, and on
  Cloudflare Pages that it fails closed, before you share the link.
- React Native is tested in a browser through react-native-web, not on a
  device. On a device the Expo app draws text in the platform font, because
  its fonts are not embedded yet.
- Windows is unverified: the app compiles there, but neither export nor the
  generated workspace has been run on it.
- The exports do not read the project's `fonts/` yet (spec 0015 R9): a
  family only the project provides is substituted, and the notice or the
  command's output says so. On the command line, pass `--font-dir` with fonts
  you may publish.
- `fanta-site` on the command line compiles the project's files itself and
  does not follow media linked by path (spec 0015 R9). Export Website
  exports the design as the editor loaded it.
- An instance stays its component while it changes only what the component
  exposes: text, on/off and instance swap properties, its variant, and one
  solid color on a layer. Any other override writes the instance out in place,
  with the finding `instance.inlined`.
- A `.fig` import keeps variant sets and component properties since December
  2026. A project imported before that has neither: import its `.fig` again.
  No import keeps spacing or font-size bindings (ADR 0038).
