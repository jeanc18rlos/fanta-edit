// HTTP basic auth (RFC 7617) for a shared Fanta site. Each host's adapter and
// serve.mjs run check() before serving any file from public/. The password is
// the host's FANTA_SITE_PASSWORD secret; the user name is ignored.

const challenge = 'Basic realm="Fanta design", charset="UTF-8"';
const basicCredentials = /^Basic +([A-Za-z0-9+/]+={0,2})$/i;

// The response that refuses the request, or null when it carries the password.
export async function check(request, password) {
  if (!password) {
    return new Response("This site has no password yet. Set FANTA_SITE_PASSWORD where it is hosted.\n", {
      status: 503,
      headers: {"Cache-Control": "no-store", "Content-Type": "text/plain; charset=utf-8"},
    });
  }
  if (await authorize(request.headers.get("Authorization"), password)) return null;
  return new Response("This design is shared with a password.\n", {
    status: 401,
    headers: {"WWW-Authenticate": challenge, "Content-Type": "text/plain; charset=utf-8"},
  });
}

// Whether an Authorization header value carries the password. A missing or
// empty password matches nothing.
export async function authorize(header, password) {
  const given = passwordIn(header);
  if (!password || given === null) return false;
  // Equal-length digests compared without an early exit: the time does not
  // depend on where the passwords differ, nor on their lengths.
  const [expected, actual] = await Promise.all([sha256(password), sha256(given)]);
  let difference = 0;
  for (let index = 0; index < expected.length; index++) difference |= expected[index] ^ actual[index];
  return difference === 0;
}

function passwordIn(header) {
  const match = basicCredentials.exec(header ?? "");
  if (!match) return null;
  try {
    const bytes = Uint8Array.from(atob(match[1]), character => character.charCodeAt(0));
    const credentials = new TextDecoder("utf-8", {fatal: true}).decode(bytes);
    const separator = credentials.indexOf(":");
    return separator < 0 ? null : credentials.slice(separator + 1);
  } catch {
    return null;
  }
}

async function sha256(text) {
  return new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text)));
}
