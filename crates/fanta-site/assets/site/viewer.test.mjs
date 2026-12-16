// Run with `node --test crates/fanta-site/assets/site/viewer.test.mjs`. The
// viewer imports the runtime API from beside itself, so the test loads a copy
// next to a stand-in index.js and drives a fake player and document.
import test, {after} from "node:test";
import assert from "node:assert/strict";
import {copyFileSync, mkdtempSync, rmSync, writeFileSync} from "node:fs";
import {tmpdir} from "node:os";
import {join} from "node:path";
import {fileURLToPath, pathToFileURL} from "node:url";

const directory = mkdtempSync(join(tmpdir(), "fanta-site-viewer-"));
after(() => rmSync(directory, {recursive: true, force: true}));
copyFileSync(fileURLToPath(new URL("viewer.js", import.meta.url)), join(directory, "viewer.js"));
writeFileSync(join(directory, "index.js"), "export const createRuntime = async () => globalThis.fakeRuntime;\n");
const {mountPage, mountPrototype} = await import(pathToFileURL(join(directory, "viewer.js")).href);

const diagnostic = {
  kind: "diagnostic",
  diagnostic: {code: "invalidMotionTarget", message: "motion target n_1 is absent or ambiguous in the requested scope"},
};

async function mount(view) {
  const elements = new Map();
  const select = selector => {
    if (!elements.has(selector)) {
      const handlers = {};
      elements.set(selector, {hidden: false, textContent: "", handlers, addEventListener: (name, handler) => { handlers[name] = handler; }});
    }
    return elements.get(selector);
  };
  const listeners = new Map();
  const player = {
    on: (name, listener) => listeners.set(name, [...(listeners.get(name) ?? []), listener]),
    emit: (name, event) => (listeners.get(name) ?? []).forEach(listener => listener(event)),
    getState: () => ({currentFrame: "1:2"}),
    getViewport: () => ({zoom: 1}),
    fitView() {},
    zoomAt() {},
  };
  globalThis.document = {querySelector: select, addEventListener() {}};
  globalThis.window = {};
  globalThis.fetch = async () => ({ok: true, arrayBuffer: async () => new ArrayBuffer(0)});
  globalThis.fakeRuntime = {loadBundle: async () => ({flows: [], clips: []}), createPlayer: async () => player};
  await view({page: "1:2"});
  return {player, status: select("[data-fanta-status]"), pages: select("[data-fanta-pages]")};
}

test("the play view keeps runtime diagnostics out of its status line", async context => {
  const warn = context.mock.method(console, "warn", () => {});
  const {player, status} = await mount(mountPrototype);
  player.emit("error", diagnostic);
  assert.equal(status.hidden, true);
  assert.deepEqual(warn.mock.calls.map(call => call.arguments), [[diagnostic.diagnostic.message]]);
});

test("the play view shows a failure until the prototype navigates", async () => {
  const {player, status} = await mount(mountPrototype);
  player.emit("error", new Error("Rendering failed"));
  assert.equal(status.hidden, false);
  assert.equal(status.textContent, "Rendering failed");
  player.emit("navigate", {state: {}});
  assert.equal(status.hidden, true);
});

test("a page view shows failures but not runtime diagnostics", async context => {
  context.mock.method(console, "warn", () => {});
  const {player, status} = await mount(mountPage);
  player.emit("error", diagnostic);
  assert.equal(status.hidden, true);
  player.emit("error", new Error("Rendering failed"));
  assert.equal(status.hidden, false);
  assert.equal(status.textContent, "This page could not be displayed. Rendering failed");
});

test("the page menu only changes the path", async () => {
  const {pages} = await mount(mountPage);
  const choose = value => {
    globalThis.location = {href: "https://site.example/shared/web/", pathname: "/shared/web/"};
    pages.value = value;
    pages.handlers.change();
    return globalThis.location;
  };
  assert.equal(choose("../movil/").pathname, "/shared/movil/");
  for (const value of ["javascript:alert(1)", "https://elsewhere.example/"]) {
    assert.equal(choose(value).href, "https://site.example/shared/web/");
  }
});
