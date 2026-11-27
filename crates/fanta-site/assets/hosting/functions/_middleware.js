// Cloudflare Pages runs functions/_middleware.js before every request, the
// site's static files included.
import {check} from "../site-auth.mjs";

export async function onRequest({request, env, next}) {
  return (await check(request, env.FANTA_SITE_PASSWORD)) ?? next();
}
