---
status: proposed
date: 2026-11-27
decision-makers: Jean Rojas
tags: [web, security, sharing]
---

# Protect shared sites with HTTP basic auth at the host

## Context

On 2026-11-27 the founder asked for a way to share a design with people who
do not have Fanta: the project is saved as a static website that plays the
design and its prototype in the browser, and the site asks for a password
before showing anything. Teams want the same for a design system under
review.

`fanta-site` already writes a static website from a project
([ADR 0018](0018-build-the-portable-runtime-here-and-package-it-in-fanta-js.md)),
but nothing protects it: whoever has the URL sees the design. Fanta has no
hosted share service, and the backend contracts have no hosting endpoint
(`docs/cloud-engine-contracts.md`).

A static file cannot check a password by itself. Something must run on each
request: a server or the host's edge. Free edge plans also limit CPU per
request (Cloudflare Workers: about 10 ms), which rules out a slow password
hash on every request.

## Decision

Keep the shared site static and enforce HTTP basic auth where it is served,
with the password held only by whoever serves it.

- With `--basic-auth`, `fanta-site` writes the site into `public/` and, beside
  it, one adapter per supported host (Vercel Routing Middleware, Cloudflare
  Pages Functions, Netlify Edge Functions) and a local preview server for
  Node. All four call one shared check.
- The password is a secret of the host (`FANTA_SITE_PASSWORD`), set with the
  host's own command, or an environment variable for the local server. The
  exporter never takes a password, so none can be written into the files.
- The check answers `401` with a `WWW-Authenticate: Basic` challenge unless
  the request carries the password, compares SHA-256 digests in constant
  time, covers every path including the runtime's WebAssembly, and fails
  closed (`503`) when the secret is missing.
- The local preview server binds loopback by default, serves files only (no
  listings, no dot-files, nothing outside `public/`) and warns before
  binding another address, because basic auth over plain HTTP exposes the
  password.

## Options considered

1. **Basic auth at the host, password as a host secret** (chosen). Every
   browser supports it, the site stays a folder of files, the same export
   works on a laptop, Vercel, Cloudflare Pages and Netlify, and a leaked
   export reveals no secret. One shared password per site, rotated by
   changing the secret.
2. **A salted password hash written into the export.** Lets a host check
   without a secret store, but a slow hash exceeds free edge CPU limits and
   a fast one is easy to brute-force if the file leaks.
3. **Client-side encryption of the site** (a password prompt that decrypts
   the page). Works on any host with no server code, but every asset and the
   runtime must be decrypted in the page, and the whole site downloads
   before the password is checked.
4. **Fanta-hosted share links with accounts.** The strongest option
   (per-person access, revocation, comments) and the natural next step for
   the cloud program; it needs storage, accounts and billing that do not
   exist yet.
5. **The host's own password protection** (Vercel's, Netlify's). Paid on
   most plans and different on every host; Netlify's `_headers` basic auth
   needs the plaintext password in a file.

## Consequences

- Good: share a design by uploading a folder and setting one secret; nothing
  of Fanta's runs on a server.
- Good: no exported file holds the password or a hash of it.
- Bad: one password per site, no per-person access and no record of who
  looked. Anyone with the password can pass it on.
- Bad: no rate limiting, so a short password can be guessed online; the
  docs recommend a generated passphrase.
- Bad: hosts without edge code (GitHub Pages, a bare bucket) cannot protect
  the site. Each adapter is code we keep current with its host.
- Follow-up: per-person share links in the hosted product.

## Confirmation

[Spec 0016](../../specs/0016-share-a-project-as-a-password-protected-website/spec.md)'s
tests: no exported file contains the test password; the shared check gives
`503` without a secret and `401`, `401` and `200` for no credentials, a wrong
password and the right one; the local server applies it to the index, a
page and the runtime's files and refuses paths outside `public/`.

## References

- [Spec 0016](../../specs/0016-share-a-project-as-a-password-protected-website/spec.md)
- [ADR 0018](0018-build-the-portable-runtime-here-and-package-it-in-fanta-js.md),
  [ADR 0032](0032-return-to-fnx-source-and-export-plain-web.md)
- [RFC 7617, The 'Basic' HTTP Authentication Scheme](https://www.rfc-editor.org/rfc/rfc7617)
- [Vercel Routing Middleware](https://vercel.com/docs/routing-middleware),
  [Cloudflare Pages Functions middleware](https://developers.cloudflare.com/pages/functions/middleware/),
  [Netlify Edge Functions](https://docs.netlify.com/edge-functions/overview/)
- Founder direction in session, 2026-11-27
