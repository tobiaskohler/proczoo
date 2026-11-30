// Drawing the zoo into a palette framebuffer: a port of
// crates/proczoo-stage/src/stage.rs (draw_live and its helpers) and of the
// enclosure's cloud drift. Pixels are palette indices (0 = transparent);
// the theme's palette turns them into colours only when presenting.

import type { Placement } from "./scene";
import { TICK_HZ } from "./scene";

export interface Frame {
  w: number;
  h: number;
  px: Uint8Array;
}

interface Anim {
  fps: number;
  right: Frame[];
  left: Frame[];
}
interface Sprite {
  w: number;
  h: number;
  anchor: [number, number];
  anims: Record<string, Anim>;
}

export interface Pack {
  stage: { w: number; h: number; ground: number; band: [number, number]; steps: number; rank_widths: number[] };
  palettes: Record<"day" | "night" | "heat", (string | null)[]>;
  ink: Record<string, number>;
  ice: number[];
  sky: number;
  /** Whether this landscape has clouds (the moon has none). */
  cloudy: boolean;
  scenery: Frame;
  /** The pixel alphabet, for decoding frames sent later (the landscape). */
  alphabet: string;
  clouds: { span: number; items: { sprite: number; x0: number; y: number }[]; sprites: Frame[] };
  coats: number[][];
  /** Shiny colours: palette index → index. */
  shiny: number[];
  species: Record<string, { name: string; sizes: Record<string, Sprite> }>;
}

interface RawFrame {
  w: number;
  h: number;
  px: string;
}

/** Turns the generated JSON (one character per pixel) into frames. */
export function decodePack(raw: any): Pack {
  const alphabet: string = raw.alphabet;
  const lut = new Map<string, number>();
  for (let i = 0; i < alphabet.length; i++) lut.set(alphabet[i], i);
  // One character per pixel; runs of four or more are `~<char><count>.`.
  const frame = (f: RawFrame): Frame => {
    const px = new Uint8Array(f.w * f.h);
    let o = 0;
    const s = f.px;
    for (let i = 0; i < s.length && o < px.length; ) {
      if (s[i] === "~") {
        const c = lut.get(s[i + 1]) ?? 0;
        const dot = s.indexOf(".", i + 2);
        const n = parseInt(s.slice(i + 2, dot), 10);
        px.fill(c, o, Math.min(o + n, px.length));
        o += n;
        i = dot + 1;
      } else {
        px[o++] = lut.get(s[i]) ?? 0;
        i++;
      }
    }
    return { w: f.w, h: f.h, px };
  };
  const species: Pack["species"] = {};
  for (const [name, sp] of Object.entries<any>(raw.species)) {
    const sizes: Record<string, Sprite> = {};
    for (const [size, s] of Object.entries<any>(sp.sizes)) {
      const anims: Record<string, Anim> = {};
      for (const [an, a] of Object.entries<any>(s.anims)) {
        anims[an] = { fps: a.fps, right: a.right.map(frame), left: a.left.map(frame) };
      }
      sizes[size] = { w: s.w, h: s.h, anchor: s.anchor, anims };
    }
    species[name] = { name: sp.name ?? name, sizes };
  }
  return {
    stage: raw.stage,
    palettes: raw.palettes,
    ink: raw.ink,
    ice: raw.ice,
    sky: raw.sky,
    cloudy: true,
    scenery: frame(raw.scenery),
    alphabet,
    clouds: { span: raw.clouds.span, items: raw.clouds.items, sprites: raw.clouds.sprites.map(frame) },
    coats: raw.coats,
    shiny: raw.shiny,
    species,
  };
}

/** This computer's landscape, sent by the server with the first snapshot:
 *  the sky colour and the scenery. Anything that does not fit the stage is
 *  ignored and the meadow stays. */
export function applyScenery(pack: Pack, raw: any): boolean {
  if (!raw || typeof raw.sky !== "number" || !raw.scenery) return false;
  const f = raw.scenery as RawFrame;
  if (f.w !== pack.stage.w || f.h !== pack.stage.h || typeof f.px !== "string") return false;
  if (raw.sky < 1 || raw.sky >= pack.palettes.day.length) return false;
  pack.scenery = decodeFrame(pack.alphabet, f);
  pack.sky = raw.sky;
  pack.cloudy = raw.clouds !== false;
  return true;
}

/** One frame from its text form (one character per pixel; runs of four or
 *  more are `~<char><count>.`). */
export function decodeFrame(alphabet: string, f: RawFrame): Frame {
  const lut = new Map<string, number>();
  for (let i = 0; i < alphabet.length; i++) lut.set(alphabet[i], i);
  const px = new Uint8Array(f.w * f.h);
  let o = 0;
  const s = f.px;
  for (let i = 0; i < s.length && o < px.length; ) {
    if (s[i] === "~") {
      const c = lut.get(s[i + 1]) ?? 0;
      const dot = s.indexOf(".", i + 2);
      if (dot < 0) break;
      const n = parseInt(s.slice(i + 2, dot), 10);
      px.fill(c, o, Math.min(o + n, px.length));
      o += n;
      i = dot + 1;
    } else {
      px[o++] = lut.get(s[i]) ?? 0;
      i++;
    }
  }
  return { w: f.w, h: f.h, px };
}

const ORDER = ["S", "M", "L", "XL", "K"];
const idiv = (a: number, b: number) => Math.trunc(a / b);
const mod = (a: number, b: number) => ((a % b) + b) % b;

export class Canvas {
  px: Uint8Array;
  constructor(
    public w: number,
    public h: number,
  ) {
    this.px = new Uint8Array(w * h);
  }
  set(x: number, y: number, i: number) {
    if (x >= 0 && y >= 0 && x < this.w && y < this.h) this.px[y * this.w + x] = i;
  }
  get(x: number, y: number) {
    return this.px[y * this.w + x];
  }
  fillRect(x: number, y: number, w: number, h: number, i: number) {
    for (let yy = Math.max(y, 0); yy < Math.min(y + h, this.h); yy++)
      for (let xx = Math.max(x, 0); xx < Math.min(x + w, this.w); xx++) this.px[yy * this.w + xx] = i;
  }
  /** Copies the non-transparent pixels of `f`, optionally recoloured. */
  blit(f: Frame, x: number, y: number, map?: (i: number) => number) {
    for (let fy = 0; fy < f.h; fy++) {
      const ty = y + fy;
      if (ty < 0 || ty >= this.h) continue;
      for (let fx = 0; fx < f.w; fx++) {
        const i = f.px[fy * f.w + fx];
        if (i === 0) continue;
        const tx = x + fx;
        if (tx < 0 || tx >= this.w) continue;
        this.px[ty * this.w + tx] = map ? map(i) : i;
      }
    }
  }
}

/** Clouds move one pixel every 2 seconds. */
export const cloudDrift = (tick: number) => idiv(tick, 40);

/** Sky, drifting clouds and the scenery in front of them. */
export function drawBackground(pack: Pack, c: Canvas, drift: number) {
  c.px.fill(0);
  c.fillRect(0, 0, c.w, pack.stage.ground, pack.sky);
  const { span, items, sprites } = pack.clouds;
  if (pack.cloudy) for (const it of items) c.blit(sprites[it.sprite], mod(it.x0 + drift, span) - 30, it.y);
  c.blit(pack.scenery, 0, 0);
}

function shrink(size: string, steps: number): string {
  let i = Math.max(ORDER.indexOf(size), 0);
  for (let k = 0; k < steps; k++) i = i === 1 ? 0 : Math.max(i - 1, 0);
  return ORDER[i];
}

/** The frame a placement shows and its top-left corner. */
export function poseFrame(pack: Pack, p: Placement): { f: Frame; x: number; y: number } | null {
  const sp = pack.species[p.species];
  if (!sp) return null;
  const wanted = ORDER.indexOf(shrink(p.size, pack.stage.steps));
  // The largest sprite not larger than wanted, else the smallest.
  const have = ORDER.filter((s) => sp.sizes[s]);
  const fit = have.filter((s) => ORDER.indexOf(s) <= wanted);
  const size = fit.length ? fit[fit.length - 1] : have[0];
  const sprite = sp.sizes[size];
  const anim = sprite.anims[p.anim];
  if (!anim) return null;
  const frames = p.facingLeft ? anim.left : anim.right;
  if (!frames.length) return null;
  const idx = Math.floor((p.animTicks * anim.fps) / TICK_HZ) % frames.length;
  const ax = p.facingLeft ? sprite.w - sprite.anchor[0] : sprite.anchor[0];
  const ay = sprite.anchor[1];
  return { f: frames[idx], x: p.x - ax, y: p.feetY - ay };
}

export interface Drawn {
  id: Placement["id"];
  left: number;
  top: number;
  width: number;
  height: number;
  me: boolean;
}

/** Draws the creatures with their mood overlays and effects. */
export function drawLive(pack: Pack, c: Canvas, placements: Placement[], selected: string | null, tick: number): Drawn[] {
  const ink = (ch: string) => pack.ink[ch] ?? 1;
  const drawn: Drawn[] = [];
  const coats = pack.coats;
  for (const p of placements) {
    const pf = poseFrame(pack, p);
    if (!pf) continue;
    const { f, x, y } = pf;
    const w = f.w;
    const h = f.h;
    const salt = p.id ? p.id.pid : 0;
    if (p.effect?.[0] === "egg") drawEgg(c, ink, x + idiv(w, 2), p.feetY, p.effect[1]);
    if (p.effect?.[0] === "puff") drawPuff(c, ink, x + idiv(w, 2), y + idiv(h, 2), h, p.effect[1]);
    if (!p.sprite) continue;
    if (p.mood === "frozen") blitIced(c, pack, ink, f, x, y);
    else if (p.shiny) c.blit(f, x, y, (i) => pack.shiny[i] ?? i);
    else if (p.species === "critter" && p.variant % coats.length !== 0) {
      const from = coats[0];
      const to = coats[p.variant % coats.length];
      c.blit(f, x, y, (i) => {
        const k = from.indexOf(i);
        return k >= 0 ? to[k] : i;
      });
    } else c.blit(f, x, y);
    if (p.mood === "asleep") drawSleep(c, ink, x + idiv(w * 2, 3), y, tick, salt);
    else if (p.mood === "stuck") drawMud(c, ink, x, p.feetY, w);
    else if (p.mood === "awake" && p.cpu > 100) drawSteam(c, ink, x + idiv(w, 2), y, tick, salt);
    else if (p.mood === "awake" && p.cpu > 80) drawSweat(c, ink, x, y, w, tick, salt);
    if (p.shiny && p.mood !== "frozen") drawGlint(c, ink, x, y, w, h, tick, salt);
    if (p.effect?.[0] === "sparkle") drawSparkle(c, ink, x + idiv(w, 2), y + idiv(h, 2), Math.max(w, h), p.effect[1]);
    if (p.id && selected === `${p.id.pid}:${p.id.start_time}`) drawMarker(c, ink, x + idiv(w, 2), y - 2, tick);
    drawn.push({ id: p.id, left: x, top: y, width: w, height: h, me: p.me });
  }
  return drawn;
}

/** The picture moved by a few pixels (the quake); edges repeat. */
export function shaken(src: Canvas, dx: number, dy: number): Canvas {
  if (dx === 0 && dy === 0) return src;
  const out = new Canvas(src.w, src.h);
  for (let y = 0; y < src.h; y++)
    for (let x = 0; x < src.w; x++) {
      const sx = Math.min(Math.max(x - dx, 0), src.w - 1);
      const sy = Math.min(Math.max(y - dy, 0), src.h - 1);
      out.px[y * src.w + x] = src.px[sy * src.w + sx];
    }
  return out;
}

type Ink = (ch: string) => number;

function blitIced(c: Canvas, pack: Pack, ink: Ink, f: Frame, x: number, y: number) {
  const [mid, light, white] = [ink("S"), ink("C"), ink("W")];
  const { w, h } = f;
  for (let bx = -1; bx <= w; bx++) {
    c.set(x + bx, y - 1, white);
    c.set(x + bx, y + h - 1, light);
  }
  for (let by = 0; by < h; by++) {
    c.set(x - 1, y + by, light);
    c.set(x + w, y + by, light);
  }
  void mid;
  for (let fy = 0; fy < h; fy++)
    for (let fx = 0; fx < w; fx++) {
      const i = f.px[fy * w + fx];
      if (i !== 0) c.set(x + fx, y + fy, pack.ice[i]);
    }
  c.set(x + 1, y + 1, white);
  c.set(x + 2, y + 1, white);
  c.set(x + 1, y + 2, white);
}

function drawSleep(c: Canvas, ink: Ink, x: number, top: number, tick: number, salt: number) {
  const Z = ["####", "..#.", ".#..", "####"];
  const col = ink("w");
  for (let k = 0; k < 2; k++) {
    const phase = (idiv(tick, 8) + salt * 7 + k * 5) % 10;
    const zx = x + idiv(phase, 3) + k * 3;
    const zy = top - 3 - phase;
    if (phase > 8) continue;
    Z.forEach((row, dy) => [...row].forEach((ch, dx) => ch === "#" && c.set(zx + dx, zy + dy, col)));
  }
}

function drawMud(c: Canvas, ink: Ink, x: number, feet: number, w: number) {
  const [dark, mud, wet] = [ink("n"), ink("m"), ink("u")];
  const inset = Math.max(idiv(w, 8), 1);
  for (let mx = x - 1; mx < x + w + 1; mx++) c.set(mx, feet, dark);
  for (let mx = x + inset - 2; mx < x + w - inset + 2; mx++) c.set(mx, feet - 1, mud);
  for (let mx = x + inset; mx < x + w - inset; mx++) c.set(mx, feet - 2, mud);
  for (let k = 0; k < 3; k++) c.set(x + inset + 1 + k * Math.max(idiv(w, 3), 2), feet - 2, wet);
}

function drawMarker(c: Canvas, ink: Ink, cx: number, above: number, tick: number) {
  const [fill, edge] = [ink("y"), ink("O")];
  const bob = idiv(tick, 6) % 2;
  const base = above - 3 - bob;
  for (const [dy, half] of [[0, 2], [1, 1], [2, 0]]) {
    for (let dx = -half; dx <= half; dx++) c.set(cx + dx, base + dy, Math.abs(dx) === half ? edge : fill);
  }
}

function drawEgg(c: Canvas, ink: Ink, cx: number, feet: number, age: number) {
  const EGG = ["..###..", ".#####.", ".##o##.", "#######", "##o####", "#####o#", "#######", ".#####.", "..###.."];
  const [shell, spot, edge, crack] = [ink("e"), ink("t"), ink("u"), ink("n")];
  const period = age < 12 ? 0 : age < 28 ? 8 : 4;
  const tilt = period === 0 ? 0 : idiv(age, idiv(period, 2)) % 2 === 0 ? -1 : 1;
  const top = feet - EGG.length + 1;
  EGG.forEach((row, dy) => {
    const lean = idiv(tilt * (EGG.length - dy), 6);
    for (let dx = 0; dx < row.length; dx++) {
      const ch = row[dx];
      let col: number;
      if (ch === "#") col = shell;
      else if (ch === "o") col = spot;
      else continue;
      const left = dx === 0 ? undefined : row[dx - 1];
      const right = row[dx + 1];
      const outline = left === undefined || left === "." || right === undefined || right === ".";
      c.set(cx - 3 + dx + lean, top + dy, outline ? edge : col);
    }
  });
  if (age >= 30) [0, -1, 0, -1, 0].forEach((dy, k) => c.set(cx - 2 + k, top + 4 + dy, crack));
}

/** A little star that twinkles at a shiny creature's edge now and then. */
function drawGlint(c: Canvas, ink: Ink, x: number, y: number, w: number, h: number, tick: number, salt: number) {
  const phase = (tick + salt * 13) % 40;
  if (phase >= 8) return;
  const spot = idiv(tick + salt * 13, 40) + salt;
  const s = spot % 4;
  const [gx, gy] = s === 0 ? [x + 1, y + 1] : s === 1 ? [x + w - 2, y + 2] : s === 2 ? [x + w - 3, y + idiv(h, 2)] : [x + 2, y + idiv(h, 2) - 1];
  c.set(gx, gy, ink("W"));
  if (phase >= 2 && phase < 6) for (const [dx, dy] of [[-1, 0], [1, 0], [0, -1], [0, 1]]) c.set(gx + dx, gy + dy, ink("y"));
}

function drawSparkle(c: Canvas, ink: Ink, cx: number, cy: number, size: number, age: number) {
  const [bright, warm] = [ink("W"), ink("y")];
  const r = idiv(size, 2) + idiv(age, 2);
  const DIRS = [[1, 0], [1, 1], [0, 1], [-1, 1], [-1, 0], [-1, -1], [0, -1], [1, -1]];
  DIRS.forEach(([dx, dy], k) => {
    if ((k + age) % 3 === 0) return;
    const x = cx + dx * r;
    const y = cy + idiv(dy * r * 2, 3);
    c.set(x, y, bright);
    if (age < 8) {
      c.set(x + 1, y, warm);
      c.set(x - 1, y, warm);
      c.set(x, y + 1, warm);
      c.set(x, y - 1, warm);
    }
  });
}

function drawPuff(c: Canvas, ink: Ink, cx: number, cy: number, size: number, age: number) {
  const [light, mid, dark] = [ink("w"), ink("g"), ink("s")];
  const blobs = [[-4, 0, 3], [3, -1, 4], [0, -4, 3], [-1, 3, 2], [5, 3, 2]];
  const scale = Math.max(idiv(size, 12), 1);
  blobs.forEach(([bx, by, br], k) => {
    const r = br * scale + idiv(age, 4);
    const ox = cx + bx * scale + Math.sign(bx) * idiv(age, 3);
    const oy = cy + by * scale - idiv(age, 2);
    for (let y = -r; y <= r; y++)
      for (let x = -r; x <= r; x++) {
        const d = x * x + y * y;
        if (d > r * r) continue;
        if (age > 10 && mod(x + y + k + age, 3) === 0) continue;
        if (age > 15 && mod(x * 3 + y, 2) === 0) continue;
        const col = d > (r - 1) * (r - 1) ? dark : y < idiv(-r, 3) ? light : mid;
        c.set(ox + x, oy + y, col);
      }
  });
}

function drawSweat(c: Canvas, ink: Ink, x: number, top: number, w: number, tick: number, salt: number) {
  const [drop, shine] = [ink("S"), ink("C")];
  for (let k = 0; k < 2; k++) {
    const phase = (idiv(tick, 3) + salt * 5 + k * 4) % 8;
    const side = k === 0 ? -1 : 1;
    const dx = x + (side < 0 ? 1 : w - 2) + side * phase;
    const dy = top + 2 + idiv(phase * phase, 6);
    c.set(dx, dy, shine);
    c.set(dx, dy + 1, drop);
  }
}

function drawSteam(c: Canvas, ink: Ink, cx: number, top: number, tick: number, salt: number) {
  const [light, mid] = [ink("W"), ink("w")];
  for (let k = 0; k < 3; k++) {
    const phase = (idiv(tick, 4) + salt * 3 + k * 3) % 9;
    const x = cx - 3 + k * 3 + (phase % 4 < 2 ? 0 : 1);
    const y = top - 1 - phase;
    c.set(x, y, phase < 4 ? light : mid);
    if (phase < 6) c.set(x + 1, y, mid);
  }
}

/** Rain: short slanted streaks over the whole stage (memory is tight). */
export function drawRain(c: Canvas, ink: Ink, tick: number) {
  const [streak, splash] = [ink("C"), ink("S")];
  const { w, h } = c;
  const drops = Math.max(idiv(w * h, 180), 8);
  for (let k = 0; k < drops; k++) {
    const seed = (Math.imul(k, 0x9e3779b9) ^ 0x5bd1e995) >>> 0;
    const x0 = seed % w;
    const speed = 3 + ((seed >>> 8) % 2);
    const y = mod((seed >>> 12) + tick * speed, h + 6) - 6;
    const x = mod(x0 - idiv(y, 4), w);
    for (let t = 0; t < 3; t++) c.set(x - idiv(t, 4), y + t, streak);
    if (y + 3 >= h - 2) {
      c.set(x - 1, h - 1, splash);
      c.set(x + 1, h - 1, splash);
    }
  }
}
