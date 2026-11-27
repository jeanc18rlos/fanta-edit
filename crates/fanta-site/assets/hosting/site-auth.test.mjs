// Run with `node --test crates/fanta-site/assets/hosting/site-auth.test.mjs`.
// Each host's adapter runs from a copy of this folder, beside a stand-in
// @vercel/functions whose next() marks the response as Vercel's does.
import test, {after} from "node:test";
import assert from "node:assert/strict";
import {cpSync, mkdirSync, mkdtempSync, rmSync, writeFileSync} from "node:fs";
import {tmpdir} from "node:os";
import {join} from "node:path";
import {fileURLToPath, pathToFileURL} from "node:url";

const directory = mkdtempSync(join(tmpdir(), "fanta-site-auth-"));
after(() => rmSync(directory, {recursive: true, force: true}));
cpSync(fileURLToPath(new URL(".", import.meta.url)), directory, {recursive: true});
const vercelFunctions = join(directory, "node_modules", "@vercel", "functions");
mkdirSync(vercelFunctions, {recursive: true});
writeFileSync(join(vercelFunctions, "package.json"), '{"name": "@vercel/functions", "type": "module", "main": "index.js"}\n');
writeFileSync(join(vercelFunctions, "index.js"), 'export const next = () => new Response(null, {headers: {"x-middleware-next": "1"}});\n');

const load = path => import(pathToFileURL(join(directory, path)).href);
const {authorize, check} = await load("site-auth.mjs");
const {default: vercel} = await load("middleware.js");
const {onRequest: cloudflare} = await load("functions/_middleware.js");
const {default: netlify} = await load("netlify/edge-functions/fanta-auth.js");

const staticFile = async () => new Response(null, {headers: {"x-middleware-next": "1"}});
const hosts = {
  Vercel: (request, secret) => {
    if (secret === undefined) delete process.env.FANTA_SITE_PASSWORD;
    else process.env.FANTA_SITE_PASSWORD = secret;
    return vercel(request);
  },
  "Cloudflare Pages": (request, secret) => cloudflare({request, env: {FANTA_SITE_PASSWORD: secret}, next: staticFile}),
  Netlify: (request, secret) => {
    globalThis.Netlify = {env: {get: name => (name === "FANTA_SITE_PASSWORD" ? secret : undefined)}};
    return netlify(request, {next: staticFile});
  },
};

const secret = "correct horse battery staple";
const basic = credentials => `Basic ${Buffer.from(credentials).toString("base64")}`;
const request = authorization =>
  new Request("https://design.example/fanta/fanta_runtime_wasm.wasm", {
    headers: authorization === null ? {} : {Authorization: authorization},
  });

for (const [host, serve] of Object.entries(hosts)) {
  test(`${host}: without a secret the site answers 503, never cached`, async () => {
    for (const missing of [undefined, ""]) {
      const response = await serve(request(basic(`visitor:${secret}`)), missing);
      assert.equal(response.status, 503);
      assert.equal(response.headers.get("Cache-Control"), "no-store");
    }
  });

  test(`${host}: a request without the password answers 401 with a Basic challenge`, async () => {
    const refused = {
      "no header": null,
      "a wrong password": basic("visitor:wrong horse"),
      "bad base64": "Basic not*base64",
      "another scheme": `Bearer ${Buffer.from(`visitor:${secret}`).toString("base64")}`,
      "no colon": basic(secret),
      "invalid UTF-8": `Basic ${Buffer.from([0x76, 0x3a, 0xff]).toString("base64")}`,
    };
    for (const [name, authorization] of Object.entries(refused)) {
      const response = await serve(request(authorization), secret);
      assert.equal(response.status, 401, name);
      assert.equal(response.headers.get("WWW-Authenticate"), 'Basic realm="Fanta design", charset="UTF-8"', name);
    }
  });

  test(`${host}: the right password reaches the file, whatever the user name`, async () => {
    for (const password of [secret, "pass:word:with:colons", "contraseña ñandú 🔑"]) {
      for (const user of ["", "visitor"]) {
        const response = await serve(request(basic(`${user}:${password}`)), password);
        assert.equal(response.headers.get("x-middleware-next"), "1", `${user}:${password}`);
      }
    }
  });
}

test("check passes the request on as null", async () => {
  assert.equal(await check(request(basic(`visitor:${secret}`)), secret), null);
});

test("an empty or missing password matches nothing, not even an empty one", async () => {
  assert.equal(await authorize(basic("visitor:"), ""), false);
  assert.equal(await authorize(basic("visitor:"), undefined), false);
  assert.equal(await authorize(basic(`visitor:${secret}`), secret), true);
});
