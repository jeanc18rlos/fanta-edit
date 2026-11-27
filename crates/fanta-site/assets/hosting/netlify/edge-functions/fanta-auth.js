// Netlify Edge Function for every path, the site's static files included.
import {check} from "../../site-auth.mjs";

export default async (request, context) =>
  (await check(request, Netlify.env.get("FANTA_SITE_PASSWORD"))) ?? context.next();

export const config = {path: "/*"};
