# A password-protected Fanta site

`public/` is the site. The files beside it make the host ask every visitor for
a password before it serves any file from `public/` (HTTP basic auth):
`site-auth.mjs` is the check, and each host runs it through its own adapter.
Visitors may type any user name.

The password is not in these files. Set `FANTA_SITE_PASSWORD` where the site
is served; until it is set, the site answers `503`. Use a long generated
passphrase, for example from a password manager: nothing limits how often
someone can guess. Everyone shares the one password. To revoke access, change
it and deploy again.

Run the commands below in this folder. Deploy once and check that the site
asks for the password before you share the link. On Cloudflare Pages, also set
the project to fail closed, as its section explains.

## Vercel

```sh
vercel link
vercel env add FANTA_SITE_PASSWORD --environment production --sensitive
vercel deploy --prod
```

`middleware.js` is Vercel Routing Middleware, `package.json` installs the
`@vercel/functions` it imports and `vercel.json` serves `public/`.

## Cloudflare Pages

```sh
npx wrangler pages project create my-design --production-branch main
npx wrangler pages secret put FANTA_SITE_PASSWORD --project-name my-design
npx wrangler pages deploy public --project-name my-design --branch main
```

Wrangler uploads `functions/` from the folder it runs in. Uploads from the
Cloudflare dashboard do not run Functions, so they cannot protect the site.

Before you share the link, set the project to fail closed: in the Cloudflare
dashboard, open Workers & Pages, select the project, go to Settings > Runtime >
Fail open / closed and choose Fail closed. On the Workers Free plan, the
account's Workers and Functions share 100,000 requests a day, and every
request to the site counts, wrong passwords included. Once they are used up, a
project that fails open serves `public/` without asking for the password until
midnight UTC; one that fails closed shows an error page instead. A paid
Workers plan has no daily limit.

## Netlify

```sh
netlify sites:create --name my-design
read -rs FANTA_SITE_PASSWORD
netlify env:set FANTA_SITE_PASSWORD "$FANTA_SITE_PASSWORD"
netlify deploy --prod
```

`read -rs` takes the passphrase without showing it. `netlify.toml` serves
`public/` and `netlify/edge-functions/fanta-auth.js` checks every path.

## Preview on this computer

With Node.js 20 or later:

```sh
FANTA_SITE_PASSWORD='a long passphrase' node serve.mjs
```

Then open <http://127.0.0.1:8000/>. `--port` picks another port. `--host`
makes the preview reachable from other computers, but it speaks plain HTTP, so
the password crosses the network unencrypted.

## Other hosts

GitHub Pages, a storage bucket or any host that only serves files cannot ask
for a password: whoever has the link sees the design.

Exporting again rewrites `public/` and these files, and keeps everything else
here, such as `.vercel/`, `.netlify/` and `.wrangler/`.
