// Local preview of public/ behind the same password check as the hosts:
//   FANTA_SITE_PASSWORD='a long passphrase' node serve.mjs [--port 8000] [--host 127.0.0.1]
import {createReadStream} from "node:fs";
import {realpath, stat} from "node:fs/promises";
import {createServer} from "node:http";
import {extname, join, sep} from "node:path";
import {fileURLToPath} from "node:url";
import {parseArgs} from "node:util";
import {check} from "./site-auth.mjs";

const types = new Map([
  [".html", "text/html; charset=utf-8"],
  [".js", "text/javascript; charset=utf-8"],
  [".mjs", "text/javascript; charset=utf-8"],
  [".css", "text/css; charset=utf-8"],
  [".json", "application/json"],
  [".wasm", "application/wasm"],
  [".png", "image/png"],
  [".svg", "image/svg+xml"],
  [".woff2", "font/woff2"],
  [".ttf", "font/ttf"],
]);
const loopback = ["127.0.0.1", "::1", "localhost"];

const {values: options} = parseArgs({
  options: {host: {type: "string", default: "127.0.0.1"}, port: {type: "string", default: "8000"}},
});
const password = process.env.FANTA_SITE_PASSWORD;
if (!password) {
  console.error("Set FANTA_SITE_PASSWORD to the password visitors must type, for example:");
  console.error("  FANTA_SITE_PASSWORD='a long passphrase' node serve.mjs");
  process.exit(1);
}
if (!loopback.includes(options.host)) {
  console.warn(
    `Warning: --host ${options.host} lets other computers reach this preview, and it speaks plain HTTP: ` +
      "anyone on the network can read the password a visitor types.",
  );
}
const root = await realpath(fileURLToPath(new URL("public", import.meta.url)));

const server = createServer(async (request, response) => {
  try {
    await respond(request, response);
  } catch (error) {
    console.error(error);
    if (!response.headersSent) response.writeHead(500);
    response.end();
  }
});
server.on("error", error => {
  console.error(`Could not start the preview: ${error.message}`);
  process.exit(1);
});
server.listen(Number(options.port), options.host, () => {
  const host = options.host.includes(":") ? `[${options.host}]` : options.host;
  console.log(`Serving ${root} at http://${host}:${server.address().port}/`);
});

async function respond(request, response) {
  // check() reads only the Authorization header of the web Request.
  const authorization = request.headers.authorization ?? "";
  const denial = await check(new Request("http://localhost/", {headers: {Authorization: authorization}}), password);
  if (denial) return send(request, response, denial.status, Object.fromEntries(denial.headers), await denial.text());
  if (request.method !== "GET" && request.method !== "HEAD") return send(request, response, 405, {Allow: "GET, HEAD"});
  const file = await resolve(request.url);
  if (!file) return send(request, response, 404, {"Content-Type": "text/plain; charset=utf-8"}, "Not found\n");
  response.writeHead(200, {
    "Content-Type": types.get(extname(file.path)) ?? "application/octet-stream",
    "Content-Length": file.size,
  });
  if (request.method === "HEAD") return response.end();
  createReadStream(file.path)
    .on("error", error => response.destroy(error))
    .pipe(response);
}

function send(request, response, status, headers, body = "") {
  response.writeHead(status, headers);
  response.end(request.method === "HEAD" ? undefined : body);
}

// The file a URL path names inside public/, or null. Dot segments (.., .git,
// .vercel) and links that resolve outside public/ are never served, and a
// folder serves its index.html instead of a listing.
async function resolve(url) {
  let segments;
  try {
    segments = url.split("?", 1)[0].split("/").filter(segment => segment !== "").map(decodeURIComponent);
  } catch {
    return null;
  }
  if (segments.some(segment => segment.startsWith(".") || /[\\/\0]/.test(segment))) return null;
  try {
    let path = await realpath(join(root, ...segments));
    let info = await stat(path);
    if (info.isDirectory()) {
      path = await realpath(join(path, "index.html"));
      info = await stat(path);
    }
    return path.startsWith(root + sep) && info.isFile() ? {path, size: info.size} : null;
  } catch (error) {
    // A failed file system lookup is a missing file; anything else is a bug.
    if (error.code) return null;
    throw error;
  }
}
