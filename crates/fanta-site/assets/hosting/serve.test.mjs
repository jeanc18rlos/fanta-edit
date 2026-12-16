// Run with `node --test crates/fanta-site/assets/hosting/serve.test.mjs`.
// Starts a copy of serve.mjs on a free loopback port over a temporary public/.
import test, {after, before} from "node:test";
import assert from "node:assert/strict";
import {spawn} from "node:child_process";
import {copyFileSync, mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync} from "node:fs";
import {request as httpRequest} from "node:http";
import {tmpdir} from "node:os";
import {join} from "node:path";
import {fileURLToPath} from "node:url";

const password = "a long passphrase: con ñ";
const directory = mkdtempSync(join(tmpdir(), "fanta-site-serve-"));
for (const name of ["serve.mjs", "site-auth.mjs"]) {
  copyFileSync(fileURLToPath(new URL(name, import.meta.url)), join(directory, name));
}
const site = join(directory, "public");
for (const folder of ["home", "fanta", ".vercel"]) mkdirSync(join(site, folder), {recursive: true});
writeFileSync(join(site, "index.html"), "<h1>Index</h1>");
writeFileSync(join(site, "home", "index.html"), "<h1>Home</h1>");
writeFileSync(join(site, "fanta", "fanta_runtime_wasm.wasm"), Buffer.from([0, 0x61, 0x73, 0x6d]));
writeFileSync(join(site, "fanta", "fanta-runtime.mjs"), "export default {};\n");
writeFileSync(join(site, ".vercel", "project.json"), "{}");
writeFileSync(join(directory, "secret.txt"), "outside public/");

const serve = environment =>
  spawn(process.execPath, [join(directory, "serve.mjs"), "--port", "0"], {env: environment});

let server;
let port;
before(
  async () => {
    server = serve({...process.env, FANTA_SITE_PASSWORD: password});
    port = await new Promise((resolve, reject) => {
      let output = "";
      server.stdout.on("data", chunk => {
        output += chunk;
        const listening = /http:\/\/127\.0\.0\.1:(\d+)\//.exec(output);
        if (listening) resolve(Number(listening[1]));
      });
      server.on("exit", code => reject(new Error(`serve.mjs exited with ${code}`)));
    });
  },
  {timeout: 10_000},
);
after(() => {
  server?.kill();
  rmSync(directory, {recursive: true, force: true});
});

// node:http sends the path as given, so "../" reaches the server unnormalized.
function fetchRaw(path, {method = "GET", credentials} = {}) {
  const headers = credentials === undefined ? {} : {Authorization: `Basic ${Buffer.from(credentials).toString("base64")}`};
  return new Promise((resolve, reject) => {
    const request = httpRequest({host: "127.0.0.1", port, path, method, headers}, response => {
      const chunks = [];
      response.on("data", chunk => chunks.push(chunk));
      response.on("end", () => resolve({status: response.statusCode, headers: response.headers, body: Buffer.concat(chunks)}));
    });
    request.on("error", reject);
    request.end();
  });
}

test("the index, a page and the runtime need the password", async () => {
  const files = {
    "/": ["text/html; charset=utf-8", "<h1>Index</h1>"],
    "/home/": ["text/html; charset=utf-8", "<h1>Home</h1>"],
    "/fanta/fanta_runtime_wasm.wasm": ["application/wasm", "\0asm"],
    "/fanta/fanta-runtime.mjs": ["text/javascript; charset=utf-8", "export default {};\n"],
  };
  for (const [path, [type, body]] of Object.entries(files)) {
    const anonymous = await fetchRaw(path);
    assert.equal(anonymous.status, 401, path);
    assert.equal(anonymous.headers["www-authenticate"], 'Basic realm="Fanta design", charset="UTF-8"');
    assert.equal((await fetchRaw(path, {credentials: "visitor:wrong"})).status, 401, path);
    const allowed = await fetchRaw(path, {credentials: `visitor:${password}`});
    assert.equal(allowed.status, 200, path);
    assert.equal(allowed.headers["content-type"], type, path);
    assert.equal(allowed.body.toString(), body, path);
  }
});

test("dot files, parent folders, folder listings and links out of public/ are not found", async context => {
  try {
    symlinkSync(join(directory, "secret.txt"), join(site, "leak.txt"));
  } catch (error) {
    if (error.code === "EPERM") return context.skip("creating symlinks needs a privilege here");
    throw error;
  }
  for (const path of ["/.vercel/project.json", "/../secret.txt", "/%2e%2e/secret.txt", "/leak.txt", "/fanta/"]) {
    assert.equal((await fetchRaw(path, {credentials: `visitor:${password}`})).status, 404, path);
  }
});

test("only GET and HEAD are answered, after the password", async () => {
  const credentials = `visitor:${password}`;
  assert.equal((await fetchRaw("/", {method: "PUT"})).status, 401);
  const put = await fetchRaw("/", {method: "PUT", credentials});
  assert.equal(put.status, 405);
  assert.equal(put.headers.allow, "GET, HEAD");
  const head = await fetchRaw("/home/", {method: "HEAD", credentials});
  assert.equal(head.status, 200);
  assert.equal(head.headers["content-length"], "13");
  assert.equal(head.body.length, 0);
});

test("serve.mjs refuses to start without a password", async () => {
  const environment = {...process.env};
  delete environment.FANTA_SITE_PASSWORD;
  const refused = serve(environment);
  let errors = "";
  refused.stderr.on("data", chunk => (errors += chunk));
  const code = await new Promise(resolve => refused.on("close", resolve));
  assert.equal(code, 1);
  assert.match(errors, /FANTA_SITE_PASSWORD/);
});
