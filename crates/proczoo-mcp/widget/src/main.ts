// The proczoo chat widget: the live zoo, animated in the browser.
//
// The server (`proczoo mcp`) reads the processes and sends the zoo state
// (which creatures, what happened) about every 1.5 s through the app-only
// `zoo_snapshot` tool. Animation and drawing happen here, with the same
// rules as the terminal (scene.ts / draw.ts are ports, held to the Rust
// implementation by fixtures/story.json). Read-only: nothing can be ended
// from here.
import { App } from "@modelcontextprotocol/ext-apps/app-with-deps";
import rawPack from "./generated/pack.json";
import { Canvas, applyScenery, decodePack, drawBackground, drawLive, drawRain, shaken, cloudDrift, type Drawn } from "./draw";
import { LiveScene, TICK_HZ, type Creature, type ProcId, type SceneState } from "./scene";
import { advance, pollArgs, type Cursor } from "./cursor";

const pack = decodePack(rawPack);
const W = pack.stage.w;
const H = pack.stage.h;

interface WidgetState extends SceneState {
  creatures: (Creature & { rss: number; own: boolean; orphan: boolean; processes: number; helpers: number })[];
  total_processes: number;
  creature_count: number;
  zombies: number;
  swapping: boolean;
  caption: string | null;
  weather: "day" | "night" | "heat";
}
interface Snapshot {
  boot: number;
  seq: number;
  seed: number;
  state: WidgetState;
  /** This computer's landscape (first snapshot only). */
  scenery?: unknown;
}

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const canvas = $<HTMLCanvasElement>("stage");
const wrap = $("wrap");
const captionEl = $("caption");
const statusEl = $("status");
const card = $("card");
// The canvas is the zoo's own size (192×108); the browser scales it up with
// `image-rendering: pixelated`, which costs nothing per frame.
const ctx = canvas.getContext("2d", { alpha: false })!;
const image = ctx.createImageData(W, H);

const MOODS: Record<string, string> = {
  awake: "awake", asleep: "asleep", zombie: "zombie (finished, never collected)",
  frozen: "frozen (stopped)", stuck: "stuck in the mud (waiting for the disk)",
};
const idKey = (id: ProcId) => `${id.pid}:${id.start_time}`;
const esc = (s: string) => s.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);
const mb = (b: number) => (b >= 1 << 30 ? `${(b / (1 << 30)).toFixed(1)} GB` : `${Math.max(1, Math.round(b / (1 << 20)))} MB`);

// ------------------------------------------------------------------ state ---
let scene: LiveScene | null = null;
let haveScenery = false;
let state: WidgetState | null = null;
let cursor: Cursor | null = null;
let selected: string | null = null;
let drawn: Drawn[] = [];
let theme: "light" | "dark" = "dark";
let palette = pack.palettes.day;
let rgb: [number, number, number][] = [];

function setPalette(name: "day" | "night" | "heat") {
  palette = pack.palettes[name] ?? pack.palettes.day;
  rgb = palette.map((hex) => {
    if (!hex) return [0, 0, 0];
    const v = parseInt(hex.slice(1), 16);
    return [(v >> 16) & 255, (v >> 8) & 255, v & 255];
  });
}
setPalette("day");

function applyState(snap: Snapshot) {
  if (!scene) scene = new LiveScene(snap.seed >>> 0, W, pack.stage.band);
  if (snap.scenery && applyScenery(pack, snap.scenery)) {
    haveScenery = true;
    lastShown = null;
    lastDrawnTick = -1;
  }
  // Always take the creatures (moods, CPU and who is on stage change
  // without events); the cursor only decides which events come next.
  cursor = advance(cursor, snap);
  state = snap.state;
  scene.sync(state);
  setPalette(state.weather);
  captionEl.textContent = state.caption ?? "";
  const z = state.zombies ? ` · ${state.zombies} zombie${state.zombies === 1 ? "" : "s"}` : "";
  statusEl.textContent = `${state.total_processes} processes · ${state.creature_count} creatures${z}`;
  if (selected && !state.creatures.some((c) => idKey(c.id) === selected)) closeCard();
  else if (selected) openCard(selected);
}

// ------------------------------------------------------------ the picture ---
let scale = 1;
function layout() {
  // Integer scale in device pixels, so every logical pixel is a crisp square.
  const dpr = window.devicePixelRatio || 1;
  const avail = Math.max(W, (document.body.clientWidth - 4) * dpr);
  scale = Math.max(1, Math.min(10, Math.floor(avail / W)));
  canvas.style.width = `${(W * scale) / dpr}px`;
  canvas.style.height = `${(H * scale) / dpr}px`;
  lastShown = null;
  lastLabels = "";
  lastDrawnTick = -1;
}
new ResizeObserver(layout).observe(document.body);
function watchDpr() {
  const mq = window.matchMedia(`(resolution: ${window.devicePixelRatio}dppx)`);
  mq.addEventListener("change", () => { layout(); watchDpr(); }, { once: true });
}
watchDpr();

const frame = new Canvas(W, H);
/** The picture last put on screen (indexes) and its palette. */
let lastShown: Uint8Array | null = null;
let lastRgb: unknown = null;
function render() {
  if (!scene) return;
  drawBackground(pack, frame, cloudDrift(scene.tick));
  drawn = drawLive(pack, frame, scene.placements(), selected, scene.tick);
  let shown = frame;
  const [dx, dy] = scene.shake();
  shown = shaken(frame, dx, dy);
  if (state?.swapping) drawRain(shown, (ch) => pack.ink[ch] ?? 1, scene.tick);
  placeLabels();
  // A sleeping zoo often looks the same for a while: then the screen is
  // left alone.
  const px = shown.px;
  if (lastShown && lastRgb === rgb && sameBytes(lastShown, px)) return;
  lastShown = Uint8Array.from(px);
  lastRgb = rgb;
  const d = image.data;
  for (let i = 0; i < px.length; i++) {
    const c = rgb[px[i]] ?? rgb[pack.sky];
    d[i * 4] = c[0]; d[i * 4 + 1] = c[1]; d[i * 4 + 2] = c[2]; d[i * 4 + 3] = 255;
  }
  ctx.putImageData(image, 0, 0);
}

function sameBytes(a: ArrayLike<number>, b: ArrayLike<number>) {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
  return true;
}

/** At most a few labels: "that's me", the selected one, the biggest.
 *  The page is only touched when a label changes or moves. */
let lastLabels = "";
function placeLabels() {
  if (!state) return;
  const dpr = window.devicePixelRatio || 1;
  const k = scale / dpr;
  const byKey = new Map(state.creatures.map((c) => [idKey(c.id), c]));
  const wanted: { d: Drawn; text: string; me: boolean }[] = [];
  for (const d of drawn) {
    if (!d.id) continue;
    const c = byKey.get(idKey(d.id));
    if (!c) continue;
    if (d.me) wanted.push({ d, text: `${c.label} ← that's me`, me: true });
    else if (idKey(d.id) === selected) wanted.push({ d, text: c.label, me: false });
  }
  const big = drawn
    .filter((d) => d.id && !d.me && idKey(d.id) !== selected && (byKey.get(idKey(d.id))?.rank ?? 0) >= 3)
    .sort((a, b) => b.width * b.height - a.width * a.height)
    .slice(0, 3);
  for (const d of big) wanted.push({ d, text: byKey.get(idKey(d.id!))!.label, me: false });
  const taken: [number, number, number][] = [];
  const place: { cls: string; text: string; left: string; top: string }[] = [];
  for (const w of wanted.slice(0, 5)) {
    const cx = (w.d.left + w.d.width / 2) * k;
    const top = Math.max(w.d.top * k - 2, 12);
    const half = (w.text.length * 7) / 2 + 6;
    // Labels never collide: skip one that would overlap a placed label.
    if (taken.some(([x, y, h]) => Math.abs(x - cx) < h + half && Math.abs(y - top) < 16)) continue;
    taken.push([cx, top, half]);
    place.push({
      cls: w.me ? "label me" : "label",
      text: w.text,
      left: `${Math.round(Math.min(Math.max(cx, half), (W * k) - half))}px`,
      top: `${Math.round(top)}px`,
    });
  }
  const key = JSON.stringify(place);
  if (key === lastLabels) return;
  lastLabels = key;
  wrap.querySelectorAll(".label").forEach((el) => el.remove());
  for (const p of place) {
    const el = document.createElement("div");
    el.className = p.cls;
    el.textContent = p.text;
    el.style.left = p.left;
    el.style.top = p.top;
    wrap.appendChild(el);
  }
}

// --------------------------------------------------------------- the clock ---
let running = true;
let lastStep = performance.now();
let lastDrawnTick = -1;
const TICK_MS = 1000 / TICK_HZ;
/** Drawn 10 times a second (every second tick), like the GIF export: the
 *  zoo moves in whole pixels anyway, and the chat app stays light. */
const TICKS_PER_FRAME = 2;
let timer: ReturnType<typeof setTimeout> | null = null;
function loop() {
  timer = null;
  if (!running) return;
  const now = performance.now();
  if (scene) {
    // Logic at a fixed 20 Hz.
    let steps = 0;
    while (now - lastStep >= TICK_MS && steps < 10) {
      scene.step();
      lastStep += TICK_MS;
      steps++;
    }
    if (now - lastStep > 1000) lastStep = now;
    if (scene.tick !== lastDrawnTick) {
      render();
      lastDrawnTick = scene.tick;
    }
  }
  // Wake up for the next frame only (no wake-ups at the screen's 60–120 Hz).
  const next = lastStep + TICK_MS * TICKS_PER_FRAME - performance.now();
  timer = setTimeout(loop, Math.max(5, next));
}
function setRunning(on: boolean) {
  if (on === running) return;
  running = on;
  if (on) {
    lastStep = performance.now();
    if (!timer) loop();
    void poll();
  }
}
// Pause when nobody can see it.
document.addEventListener("visibilitychange", () => setRunning(document.visibilityState === "visible"));
new IntersectionObserver((es) => setRunning(es.some((e) => e.isIntersecting))).observe(canvas);

// ----------------------------------------------------------- the card ---
canvas.addEventListener("click", (ev) => {
  const r = canvas.getBoundingClientRect();
  const x = ((ev.clientX - r.left) / r.width) * W;
  const y = ((ev.clientY - r.top) / r.height) * H;
  // Front-most first.
  const hit = [...drawn].reverse().find((d) => d.id && x >= d.left && x < d.left + d.width && y >= d.top && y < d.top + d.height);
  if (hit?.id) openCard(idKey(hit.id));
  else closeCard();
});

function openCard(key: string) {
  const c = state?.creatures.find((x) => idKey(x.id) === key);
  if (!c) return closeCard();
  selected = key;
  const species = c.mood === "zombie" ? "zombie" : c.species;
  const rows: [string, string][] = [
    ["state", MOODS[c.mood] ?? c.mood],
    ["memory", mb(c.rss)],
    ["cpu", `${c.cpu} %`],
  ];
  if (c.species === "hydra") rows.push(["heads", `${c.processes} processes`]);
  else if (c.helpers > 0) rows.push(["helpers", String(c.helpers)]);
  rows.push(["pid", String(c.id.pid)]);
  rows.push(["owner", c.own ? "you" : "another user / the system"]);
  // Names are data from the system: always escaped, never markup.
  card.innerHTML =
    `<h2>${esc(c.label)} — ${esc(pack.species[species]?.name ?? species)}${c.me ? " (that's me)" : ""}</h2>` +
    `<table>${rows.map(([k, v]) => `<tr><td>${k}</td><td>${esc(v)}</td></tr>`).join("")}</table>` +
    `<div class="row"><button id="ask" type="button">Ask Claude about this creature</button>` +
    `<button id="close" type="button">Close</button></div>`;
  card.classList.add("open");
  $("close").onclick = closeCard;
  $("ask").onclick = () => void ask(c.id.pid);
  lastDrawnTick = -1;
}

function closeCard() {
  selected = null;
  card.classList.remove("open");
  card.innerHTML = "";
  lastDrawnTick = -1;
}

async function ask(pid: number) {
  // Only the pid goes into the chat, never the process name (names are
  // untrusted text and must not arrive as the user's words).
  try {
    await app.sendMessage({
      role: "user",
      content: [{ type: "text", text: `Tell me about process ${pid} in my proczoo (use explain_creature).` }],
    });
  } catch {
    /* the host may not support messages; the card stays */
  }
}

// ------------------------------------------------------------ host / MCP ---
const app = new App({ name: "proczoo", version: "0.1.0" }, {});

function applyTheme(t: string | undefined) {
  if (t === "light" || t === "dark") theme = t;
  document.documentElement.dataset.theme = theme;
}

function asSnapshot(v: unknown): Snapshot | null {
  const s = v as Snapshot | null;
  return s && typeof s.seq === "number" && typeof s.boot === "number" && s.state && Array.isArray(s.state.creatures) ? s : null;
}

let polling = false;
let connected = false;
async function poll() {
  // Never before the handshake with the host is complete.
  if (polling || !running || !connected) return;
  polling = true;
  try {
    // Until this computer's landscape is here, ask for it too.
    const args: Record<string, unknown> = { ...pollArgs(cursor) };
    if (!haveScenery) args.scenery = true;
    const r = await app.callServerTool({ name: "zoo_snapshot", arguments: args });
    const snap = asSnapshot(r.structuredContent);
    if (snap) applyState(snap);
  } catch {
    /* next poll */
  } finally {
    polling = false;
  }
}

app.onhostcontextchanged = (c) => applyTheme(c.theme);
app.ontoolresult = (params) => {
  const snap = asSnapshot((params as { structuredContent?: unknown }).structuredContent);
  if (snap) applyState(snap);
};

async function main() {
  applyTheme(window.matchMedia?.("(prefers-color-scheme: light)").matches ? "light" : "dark");
  layout();
  loop();
  try {
    await Promise.race([
      app.connect(),
      new Promise((_, rej) => setTimeout(() => rej(new Error("no host")), 5000)),
    ]);
    applyTheme(app.getHostContext()?.theme);
    connected = true;
    void poll();
    setInterval(() => void poll(), 1500);
  } catch {
    captionEl.textContent = "No host answered. The animals are shy today.";
  }
}

void main();
