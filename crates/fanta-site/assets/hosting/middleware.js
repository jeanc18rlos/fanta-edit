// Vercel Routing Middleware. Without a matcher it runs before every request,
// the site's static files included.
import {next} from "@vercel/functions";
import {check} from "./site-auth.mjs";

export default async function middleware(request) {
  return (await check(request, process.env.FANTA_SITE_PASSWORD)) ?? next();
}
