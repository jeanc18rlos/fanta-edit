import {createRuntime} from "./index.js";

const zoomStep = 1.25;
const fitMargin = 0.92;
const lineHeight = 16;
const openableProtocols = ["http:", "https:", "mailto:"];

async function loadProgram() {
  const base = new URL(".", import.meta.url);
  const runtime = await createRuntime({moduleUrl: new URL("fanta-runtime.mjs", base), wasmUrl: new URL("fanta_runtime_wasm.wasm", base)});
  const response = await fetch(new URL("program.fanta", base));
  if (!response.ok) throw new Error(`The document could not be downloaded (HTTP ${response.status}).`);
  const program = await runtime.loadBundle(new Uint8Array(await response.arrayBuffer()));
  return {runtime, program};
}

const messageOf = error => error?.message ?? String(error);

// The player also reports diagnostics as error events: notes the runtime plays
// on past, such as a reaction's clip whose target left the screen. Only real
// failures belong in the status line.
const onFailure = (player, show) => player.on("error", event => {
  if (event?.kind === "diagnostic") console.warn(event.diagnostic.message);
  else show(event);
});

// A design can hold any URL; a javascript: one would run in this site.
const openableUrl = url => {
  try {
    const target = new URL(url, location.href);
    return openableProtocols.includes(target.protocol) ? target.href : null;
  } catch {
    return null;
  }
};

export async function mountPage({page}) {
  const canvas = document.querySelector("[data-fanta-canvas]");
  const status = document.querySelector("[data-fanta-status]");
  const level = document.querySelector("[data-fanta-zoom-level]");
  const pages = document.querySelector("[data-fanta-pages]");
  // Only the path: an assigned href could leave the site or run a javascript: URL.
  pages?.addEventListener("change", () => { location.pathname = new URL(pages.value, location.href).pathname; });

  let player;
  try {
    const {runtime, program} = await loadProgram();
    // A manual clock and no prototype input keep the page inert: it is shown,
    // never played, and its timers never start.
    player = await runtime.createPlayer({program, canvas, start: page, input: "none", clock: "manual"});
  } catch (error) {
    status.textContent = `This page could not be displayed. ${error.message}`;
    return;
  }
  status.hidden = true;
  onFailure(player, error => {
    status.hidden = false;
    status.textContent = `This page could not be displayed. ${messageOf(error)}`;
  });

  const showZoom = () => {
    if (level) level.value = `${Math.round(player.getViewport().zoom * 100)}%`;
  };
  const center = () => [canvas.clientWidth / 2, canvas.clientHeight / 2];
  const zoomBy = (factor, [x, y] = center()) => { player.zoomAt(x, y, factor); showZoom(); };
  const panBy = (deltaX, deltaY) => { if (deltaX || deltaY) player.panBy(deltaX, deltaY); };
  const fit = () => {
    player.fitView();
    // The player fits prototype frames edge to edge; a page reads as cropped
    // without a margin.
    const [x, y] = center();
    player.zoomAt(x, y, fitMargin);
    showZoom();
  };
  const point = event => {
    const box = canvas.getBoundingClientRect();
    return [event.clientX - box.left, event.clientY - box.top];
  };

  document.querySelector('[data-fanta-zoom="in"]')?.addEventListener("click", () => zoomBy(zoomStep));
  document.querySelector('[data-fanta-zoom="out"]')?.addEventListener("click", () => zoomBy(1 / zoomStep));
  document.querySelector("[data-fanta-fit]")?.addEventListener("click", fit);

  document.addEventListener("keydown", event => {
    if (event.target instanceof HTMLElement && event.target.closest("select, input, textarea")) return;
    if (event.key === "+" || event.key === "=") zoomBy(zoomStep);
    else if (event.key === "-" || event.key === "_") zoomBy(1 / zoomStep);
    else if (event.key === "0") fit();
    else return;
    event.preventDefault();
  });

  canvas.addEventListener("wheel", event => {
    event.preventDefault();
    const scale = event.deltaMode === 1 ? lineHeight : event.deltaMode === 2 ? canvas.clientHeight : 1;
    const deltaX = event.deltaX * scale;
    const deltaY = event.deltaY * scale;
    if (event.ctrlKey || event.metaKey) {
      // Trackpad pinches arrive as small ctrl-wheel deltas; bound mouse wheels.
      zoomBy(Math.exp(-Math.max(-50, Math.min(50, deltaY)) * 0.01), point(event));
    } else if (event.shiftKey && deltaX === 0) {
      panBy(-deltaY, 0);
    } else {
      panBy(-deltaX, -deltaY);
    }
  }, {passive: false});

  const pointers = new Map();
  let pinch = null;
  const pinchState = () => {
    const [first, second] = [...pointers.values()];
    return {distance: Math.hypot(second[0] - first[0], second[1] - first[1]), middle: [(first[0] + second[0]) / 2, (first[1] + second[1]) / 2]};
  };
  canvas.addEventListener("pointerdown", event => {
    if (event.pointerType === "mouse" && event.button !== 0) return;
    canvas.setPointerCapture(event.pointerId);
    pointers.set(event.pointerId, point(event));
    canvas.classList.add("dragging");
    pinch = pointers.size === 2 ? pinchState() : null;
  });
  canvas.addEventListener("pointermove", event => {
    const previous = pointers.get(event.pointerId);
    if (!previous) return;
    const current = point(event);
    pointers.set(event.pointerId, current);
    if (pointers.size === 1) {
      panBy(current[0] - previous[0], current[1] - previous[1]);
    } else if (pinch && pointers.size === 2) {
      const next = pinchState();
      panBy(next.middle[0] - pinch.middle[0], next.middle[1] - pinch.middle[1]);
      if (pinch.distance > 0 && next.distance > 0) zoomBy(next.distance / pinch.distance, next.middle);
      pinch = next;
    }
  });
  const release = event => {
    pointers.delete(event.pointerId);
    pinch = pointers.size === 2 ? pinchState() : null;
    if (pointers.size === 0) canvas.classList.remove("dragging");
  };
  canvas.addEventListener("pointerup", release);
  canvas.addEventListener("pointercancel", release);

  fit();
  window.fantaViewer = {player};
}

export async function mountPrototype() {
  const canvas = document.querySelector("[data-fanta-canvas]");
  const status = document.querySelector("[data-fanta-status]");
  const flowList = document.querySelector("[data-fanta-flows]");
  const clipList = document.querySelector("[data-fanta-clips]");
  const playClip = document.querySelector("[data-fanta-play-clip]");
  const report = error => {
    status.hidden = false;
    status.textContent = messageOf(error);
  };

  let player, flows, clips;
  try {
    const {runtime, program} = await loadProgram();
    flows = program.flows;
    clips = program.clips;
    // The package defaults play the prototype: pointer and key input on the
    // canvas and a real-time clock. Pan and zoom listeners would steal that input.
    player = await runtime.createPlayer({program, canvas, start: null});
  } catch (error) {
    status.textContent = `The prototype could not be played. ${messageOf(error)}`;
    return;
  }
  status.hidden = true;
  onFailure(player, report);
  // A message is about the screen it appeared on.
  player.on("navigate", () => { status.hidden = true; });
  player.on("link", ({url}) => {
    const target = openableUrl(url);
    if (target) window.open(target, "_blank", "noopener");
    else report(new Error(`The link ${url} was not opened.`));
  });
  const control = action => () => {
    status.hidden = true;
    try { action(); } catch (error) { report(error); }
  };

  // Restart returns to the chosen flow, or to the frame the prototype opened on.
  const opening = player.getState().currentFrame;
  if (flows.length > 0) {
    flowList.replaceChildren(...flows.map((flow, index) => new Option(flow.name || `Flow ${index + 1}`, String(index))));
    flowList.selectedIndex = flows.findIndex(flow => flow.start === opening);
    flowList.hidden = false;
    flowList.addEventListener("change", control(() => player.startFlow(Number(flowList.value))));
  }
  document.querySelector("[data-fanta-restart]").addEventListener("click", control(() => player.restart(flows[flowList.selectedIndex]?.start ?? opening)));
  document.querySelector("[data-fanta-back]").addEventListener("click", control(() => player.back()));
  if (clips.length > 0) {
    clipList.replaceChildren(...clips.map((clip, index) => new Option(clip.name || `Clip ${index + 1}`, clip.id)));
    clipList.hidden = false;
    playClip.hidden = false;
    playClip.addEventListener("click", control(() => player.playClip(clipList.value)));
  }
  window.fantaViewer = {player};
}
