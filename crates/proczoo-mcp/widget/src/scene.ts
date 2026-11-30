// The live scene: a line-by-line port of crates/proczoo-motion/src/live.rs.
//
// Same spec, same integer arithmetic, same random numbers: the story
// fixture (fixtures/story.json, generated from Rust) is replayed in the
// tests and every placement must match. Rules of the port:
//   * Rust `/` on integers truncates  -> idiv() (Math.trunc)
//   * Rust div_euclid / rem_euclid    -> Math.floor / mod()
//   * wrapping u32 multiply           -> Math.imul(...) >>> 0
//   * u32 shifts                      -> >>>

export const TICK_HZ = 20;
export const EGG_TICKS = 40;
export const SPARKLE_TICKS = 14;
const GOODBYE_TICKS = 16;
export const PUFF_TICKS = 20;
const SHAKE_TICKS = 30;
const FLEE_TICKS = 70;
const HAT_TICKS = 24;
export const RANKS = ["S", "M", "L", "XL", "K"] as const;

export interface ProcId {
  pid: number;
  start_time: number;
}
export type Mood = "awake" | "asleep" | "zombie" | "frozen" | "stuck";

export interface Creature {
  id: ProcId;
  species: string;
  label: string;
  rank: number;
  mood: Mood;
  heads: number;
  cpu: number;
  me?: boolean;
  shiny?: boolean;
}

export type ZooEvent =
  | { kind: "born"; id: ProcId; species: string; label: string; parent: ProcId | null; rss_bytes: number }
  | { kind: "died"; id: ProcId; species: string; label: string; was_zombie: boolean; age_secs: number }
  | { kind: "became_zombie"; id: ProcId; label: string }
  | { kind: "orphaned"; id: ProcId; label: string }
  | { kind: "woke"; id: ProcId; species: string; label: string; rss_bytes: number }
  | { kind: "heads"; id: ProcId; label: string; from: number; to: number }
  | { kind: "helpers"; id: ProcId; label: string; from: number; to: number };

export interface SceneState {
  creatures: Creature[];
  events: ZooEvent[];
}

export type Effect = null | ["egg", number] | ["sparkle", number] | ["puff", number];

export interface Placement {
  id: ProcId | null;
  species: string;
  size: string;
  anim: "walk" | "idle";
  animTicks: number;
  facingLeft: boolean;
  x: number;
  feetY: number;
  mood: Mood;
  label: string;
  variant: number;
  shiny: boolean;
  heads: number;
  cpu: number;
  effect: Effect;
  sprite: boolean;
  me: boolean;
}

type ExitKind = "goodbye" | "walkoff" | "reaped";

interface Actor {
  id: ProcId;
  species: string;
  rank: number;
  mood: Mood;
  label: string;
  variant: number;
  shiny: boolean;
  heads: number;
  cpu: number;
  me: boolean;
  x16: number;
  feetY: number;
  facingLeft: boolean;
  walking: boolean;
  timer: number;
  animStart: number;
  bornAt: number | null;
  exit: [ExitKind, number] | null;
  fleeUntil: number;
  errand: [ProcId, number] | null;
  homeX16: number;
}

interface Reaper {
  x16: number;
  feetY: number;
  target: ProcId | null;
  facingLeft: boolean;
  leaving: boolean;
  animStart: number;
  walking: boolean;
  hatUntil: number;
}

const idiv = (a: number, b: number) => Math.trunc(a / b);
const mod = (a: number, b: number) => ((a % b) + b) % b;
const u32 = (x: number) => x >>> 0;
const sign = (x: number) => (x > 0 ? 1 : x < 0 ? -1 : 0);

export const sameId = (a: ProcId | null | undefined, b: ProcId | null | undefined) =>
  !!a && !!b && a.pid === b.pid && a.start_time === b.start_time;
const key = (id: ProcId) => `${id.pid}:${id.start_time}`;
export const cmpId = (a: ProcId, b: ProcId) => a.pid - b.pid || a.start_time - b.start_time;

class Rng {
  private s: number;
  constructor(seed: number) {
    this.s = u32(seed) === 0 ? 0x9e3779b9 : u32(seed);
  }
  next(): number {
    let x = this.s;
    x = u32(x ^ (x << 13));
    x = u32(x ^ (x >>> 17));
    x = u32(x ^ (x << 5));
    this.s = x;
    return x;
  }
  range(lo: number, hi: number): number {
    return hi <= lo ? lo : lo + (this.next() % (hi - lo + 1));
  }
}

function mix(seed: number, id: ProcId): number {
  // `start_time as u32`: the low 32 bits.
  const lo = id.start_time % 0x1_0000_0000;
  let h = u32(seed ^ Math.imul(id.pid, 0x9e3779b9) ^ Math.imul(lo, 0x85ebca6b));
  h = u32(h ^ (h >>> 16));
  h = u32(Math.imul(h, 0x7feb352d));
  h = u32(h ^ (h >>> 15));
  return h;
}

const utf8 = new TextEncoder();
function nameHash(seed: number, name: string): number {
  let h = u32(0x811c9dc5 ^ seed);
  for (const b of utf8.encode(name)) h = u32(Math.imul(h ^ b, 0x01000193));
  return u32(h ^ (h >>> 16));
}

function halfWidth(rank: number): number {
  return [8, 12, 16, 26, 36][Math.min(rank, 4)];
}

function walk(a: { x16: number; facingLeft: boolean }, speed: number, hw: number, width: number) {
  const dir = a.facingLeft ? -1 : 1;
  a.x16 += dir * speed;
  const min = hw * 16;
  const max = Math.max(width - hw, hw) * 16;
  if (a.x16 < min || a.x16 > max) {
    a.x16 = Math.min(Math.max(a.x16, min), max);
    a.facingLeft = !a.facingLeft;
  }
}

function update(a: Actor, c: Creature) {
  a.species = c.species;
  a.rank = c.mood === "zombie" ? Math.max(c.rank, 2) : c.rank;
  a.mood = c.mood;
  a.shiny = !!c.shiny;
  a.label = c.label;
  a.heads = c.heads;
  a.cpu = c.cpu;
  a.me = !!c.me;
}

const present = (a: Actor) => a.exit === null;

export class LiveScene {
  private actors: Actor[] = [];
  private reaper: Reaper | null = null;
  private rng: Rng;
  private _tick = 0;
  private shakeUntil = 0;

  constructor(
    private seed: number,
    private width: number,
    private band: [number, number],
  ) {
    this.rng = new Rng(u32(seed ^ 0x5eed));
  }

  get tick() {
    return this._tick;
  }

  shake(): [number, number] {
    if (this._tick >= this.shakeUntil) return [0, 0];
    const P: [number, number][] = [[1, 0], [-1, 1], [0, -1], [1, 1], [-1, 0], [0, 1]];
    return P[idiv(this._tick, 2) % P.length];
  }

  sync(state: SceneState) {
    const tick = this._tick;
    const died = new Map<string, boolean>();
    const born = new Map<string, ProcId | null>();
    for (const e of state.events) {
      if (e.kind === "died") died.set(key(e.id), e.was_zombie);
      if (e.kind === "born") born.set(key(e.id), e.parent);
    }
    const visible = new Set(state.creatures.map((c) => key(c.id)));

    const byId = new Map<string, number>();
    this.actors.forEach((a, i) => {
      byId.set(key(a.id), i);
      if (a.exit !== null || visible.has(key(a.id))) return;
      const d = died.get(key(a.id));
      let exit: ExitKind;
      if (d === true && (this.reaper !== null || a.mood === "zombie")) exit = "reaped";
      else if (d !== undefined) exit = "goodbye";
      else exit = "walkoff";
      a.exit = [exit, tick];
      a.animStart = tick;
      if (exit === "walkoff") {
        a.walking = true;
        a.facingLeft = a.x16 < this.width * 8;
      }
    });
    const newcomers: Creature[] = [];
    for (const c of state.creatures) {
      const i = byId.get(key(c.id));
      if (i !== undefined && this.actors[i].exit === null) {
        const a = this.actors[i];
        if (a.mood !== c.mood) {
          a.animStart = tick;
          a.walking = false;
          a.timer = 0;
        }
        update(a, c);
      } else if (i !== undefined && this.actors[i].exit?.[0] === "walkoff") {
        const a = this.actors[i];
        a.exit = null;
        update(a, c);
      } else if (i !== undefined) {
        // leaving for good
      } else {
        newcomers.push(c);
      }
    }
    for (const c of newcomers) {
      const h = mix(this.seed, c.id);
      const a: Actor = {
        id: c.id,
        species: "",
        rank: 0,
        mood: c.mood,
        label: c.label,
        variant: nameHash(this.seed, c.label),
        shiny: !!c.shiny,
        heads: c.heads,
        cpu: 0,
        me: false,
        x16: 0,
        feetY: 0,
        facingLeft: (h & 1) === 0,
        walking: false,
        timer: h % 40,
        animStart: tick,
        bornAt: null,
        exit: null,
        fleeUntil: 0,
        errand: null,
        homeX16: 0,
      };
      update(a, c);
      const hw = halfWidth(a.rank);
      const isBorn = born.has(key(c.id));
      const parentId = born.get(key(c.id)) ?? null;
      const parent = parentId ? this.actors.find((x) => sameId(x.id, parentId) && present(x)) : undefined;
      let x: number;
      if (isBorn && parent) {
        const side = (h & 2) === 0 ? -1 : 1;
        x = idiv(parent.x16, 16) + side * (halfWidth(parent.rank) + hw + 2);
      } else {
        x = this.widestGap() + (h % 9) - 4;
      }
      x = Math.min(Math.max(x, hw), Math.max(this.width - hw, hw));
      if (isBorn) a.bornAt = tick;
      const [lo, hi] = this.band;
      let depth: number;
      if (a.mood === "zombie") depth = 80 + ((h >>> 8) % 21);
      else if (a.rank === 4) depth = 0;
      else if (a.rank === 3) depth = 15;
      else depth = 30 + ((h >>> 8) % 71);
      a.x16 = x * 16;
      a.homeX16 = a.x16;
      if (parent && a.bornAt !== null) a.feetY = Math.max(parent.feetY, lo + idiv((hi - lo) * 30, 100));
      else a.feetY = lo + idiv(Math.max(hi - lo, 0) * depth, 100);
      this.actors.push(a);
    }
    // Rust sorts by (feet_y, id); a stable sort with the same key.
    this.actors.sort((p, q) => p.feetY - q.feetY || cmpId(p.id, q.id));

    for (const e of state.events) {
      if (e.kind === "woke" && e.species === "kaiju") this.quake(e.id);
      else if (e.kind === "orphaned") {
        const orphanHere = this.actors.some((a) => sameId(a.id, e.id) && present(a));
        const g = this.actors.find((a) => a.species === "oma_init" && present(a));
        if (g && orphanHere) g.errand = [e.id, tick];
      }
    }
    this.callReaper();
  }

  private quake(kaiju: ProcId) {
    const k = this.actors.find((a) => sameId(a.id, kaiju) && present(a));
    if (!k) return;
    const kx = k.x16;
    this.shakeUntil = this._tick + SHAKE_TICKS;
    for (const a of this.actors) {
      if (present(a) && a.rank <= 1 && a.mood !== "zombie" && a.species !== "oma_init") {
        a.fleeUntil = this._tick + FLEE_TICKS;
        a.facingLeft = a.x16 < kx;
        a.animStart = this._tick;
      }
    }
  }

  private callReaper() {
    const z = this.actors.find((a) => a.mood === "zombie" && (a.exit === null || a.exit[0] === "reaped"));
    const tick = this._tick;
    const r = this.reaper;
    if (r === null && z) {
      this.reaper = {
        x16: (this.width + 20) * 16,
        feetY: z.feetY,
        target: z.id,
        facingLeft: true,
        leaving: false,
        animStart: tick,
        walking: true,
        hatUntil: 0,
      };
    } else if (r !== null && z && !sameId(r.target, z.id)) {
      r.target = z.id;
      r.feetY = z.feetY;
      r.leaving = false;
    } else if (r !== null && !z && !r.leaving) {
      r.leaving = true;
      r.target = null;
    }
  }

  private widestGap(): number {
    const spans = this.actors
      .filter(present)
      .map((a) => {
        const x = Math.floor(a.x16 / 16);
        const hw = halfWidth(a.rank);
        return [x - hw, x + hw] as [number, number];
      })
      .sort((p, q) => p[0] - q[0] || p[1] - q[1]);
    let best = idiv(this.width, 2);
    let bestLen = -1;
    let edge = 0;
    for (const [l, r] of [...spans, [this.width, this.width] as [number, number]]) {
      if (l - edge > bestLen) {
        bestLen = l - edge;
        best = idiv(edge + l, 2);
      }
      edge = Math.max(edge, r);
    }
    return best;
  }

  step() {
    this._tick += 1;
    const tick = this._tick;
    const width = this.width;
    const spans = this.actors
      .filter((a) => present(a) && (a.bornAt === null || tick - a.bornAt >= EGG_TICKS))
      .map((a) => ({ id: a.id, x: a.x16, hw: halfWidth(a.rank) * 16, feet: a.feetY }));
    const crowded = (id: ProcId, from: number, to: number, hw: number, feet: number) =>
      spans.some(
        (o) =>
          !sameId(o.id, id) &&
          Math.abs(o.feet - feet) < 14 &&
          Math.abs(to - o.x) < hw + o.hw - 4 * 16 &&
          Math.abs(to - o.x) < Math.abs(from - o.x),
      );
    const xs = new Map<string, number>();
    for (const a of this.actors) xs.set(key(a.id), a.x16);

    for (const a of this.actors) {
      const hw = halfWidth(a.rank);
      if (a.exit !== null) {
        const [kind] = a.exit;
        if (kind === "walkoff") {
          a.x16 += (a.facingLeft ? -1 : 1) * 12;
        } else if (kind === "goodbye") {
          a.walking = false;
        } else {
          a.walking = true;
          walk(a, 3, hw, width);
        }
        continue;
      }
      if (a.bornAt !== null && tick - a.bornAt < EGG_TICKS) continue;
      if (tick < a.fleeUntil) {
        if (!a.walking) a.animStart = tick;
        a.walking = true;
        walk(a, 22, hw, width);
        continue;
      }
      if (a.errand !== null) {
        const [orphan, since] = a.errand;
        const ox = xs.get(key(orphan));
        const target = ox !== undefined && tick - since < 400 ? ox : undefined;
        let goal: number;
        if (target !== undefined && tick - since < 160) {
          goal = target + (hw + 10) * 16 * (target > a.homeX16 ? -1 : 1);
        } else goal = a.homeX16;
        const d = goal - a.x16;
        const was = a.walking;
        a.walking = Math.abs(d) > 16;
        if (a.walking) {
          a.facingLeft = d < 0;
          a.x16 += sign(d) * 8;
        } else if (goal === a.homeX16 && tick - since > 30) {
          a.errand = null;
          a.facingLeft = false;
        }
        if (a.walking !== was) a.animStart = tick;
        continue;
      }
      if (a.mood === "awake") {
        if (a.timer === 0) {
          a.walking = this.rng.range(1, 100) > 45;
          a.timer = a.walking ? this.rng.range(30, 110) : this.rng.range(20, 80);
          if (a.walking && this.rng.range(1, 3) === 1) a.facingLeft = !a.facingLeft;
          a.animStart = tick;
        } else a.timer -= 1;
        if (a.walking) {
          const speed = 6 + idiv(Math.min(a.cpu, 200), 12);
          const dir = a.facingLeft ? -1 : 1;
          if (crowded(a.id, a.x16, a.x16 + dir * speed, hw * 16, a.feetY)) a.facingLeft = !a.facingLeft;
          else walk(a, speed, hw, width);
        }
      } else if (a.mood === "zombie") {
        a.walking = true;
        walk(a, 3, hw, width);
      } else {
        a.walking = a.mood === "stuck";
      }
    }
    this.actors = this.actors.filter((a) => {
      if (a.exit === null) return true;
      const [kind, since] = a.exit;
      if (kind === "goodbye") return tick - since < GOODBYE_TICKS + PUFF_TICKS;
      if (kind === "walkoff") {
        const x = idiv(a.x16, 16);
        return x > -40 && x < width + 40;
      }
      return true;
    });
    this.stepReaper();
  }

  private stepReaper() {
    const tick = this._tick;
    const width = this.width;
    const r = this.reaper;
    if (r === null) return;
    if (tick < r.hatUntil) return;
    const ti = r.target ? this.actors.findIndex((a) => sameId(a.id, r.target)) : -1;
    let goal: number | null = null;
    if (ti >= 0) goal = this.actors[ti].x16 + 20 * 16;
    else if (r.leaving) goal = (width + 40) * 16;
    if (goal !== null) {
      const d = goal - r.x16;
      const was = r.walking;
      r.walking = Math.abs(d) > 16;
      if (r.walking) {
        r.facingLeft = d < 0;
        r.x16 += sign(d) * 10;
      }
      if (r.walking !== was) r.animStart = tick;
      if (!r.walking && ti >= 0 && this.actors[ti].exit?.[0] === "reaped") {
        this.actors[ti].exit = ["goodbye", Math.max(tick - GOODBYE_TICKS, 0)];
        this.actors[ti].mood = "asleep";
        r.hatUntil = tick + HAT_TICKS;
        r.facingLeft = true;
        r.target = null;
        r.animStart = tick;
      }
    }
    if (r.target === null && tick >= r.hatUntil && !r.leaving) {
      this.callReaper();
      if (this.reaper && this.reaper.target === null) this.reaper.leaving = true;
    }
    if (this.reaper && this.reaper.leaving && this.reaper.x16 > (width + 30) * 16) this.reaper = null;
  }

  placements(): Placement[] {
    const tick = this._tick;
    const out: Placement[] = this.actors.map((a) => {
      let effect: Effect = null;
      let sprite = true;
      if (a.exit && a.exit[0] === "goodbye" && tick - a.exit[1] >= GOODBYE_TICKS) {
        effect = ["puff", tick - a.exit[1] - GOODBYE_TICKS];
        sprite = false;
      } else if (a.bornAt !== null && tick - a.bornAt < EGG_TICKS) {
        effect = ["egg", tick - a.bornAt];
        sprite = false;
      } else if (a.bornAt !== null && tick - a.bornAt < EGG_TICKS + SPARKLE_TICKS) {
        effect = ["sparkle", tick - a.bornAt - EGG_TICKS];
      }
      let hop = 0;
      if (a.exit && a.exit[0] === "goodbye" && tick - a.exit[1] < GOODBYE_TICKS) {
        hop = (tick - a.exit[1]) % 8 < 4 ? 1 : 0;
      }
      return {
        id: a.id,
        species: a.mood === "zombie" ? "zombie" : a.species,
        size: RANKS[Math.min(a.rank, 4)],
        anim: a.walking ? "walk" : "idle",
        animTicks: a.mood === "frozen" ? 0 : tick - a.animStart,
        facingLeft: a.facingLeft,
        x: Math.floor(a.x16 / 16),
        feetY: a.feetY - hop,
        mood: a.mood,
        label: a.label,
        variant: a.variant,
        shiny: a.shiny,
        heads: a.heads,
        cpu: a.cpu,
        effect,
        sprite,
        me: a.me,
      };
    });
    const r = this.reaper;
    if (r) {
      out.push({
        id: null,
        species: "reaper",
        size: "L",
        anim: r.walking ? "walk" : "idle",
        animTicks: tick - r.animStart,
        facingLeft: r.facingLeft,
        x: Math.floor(r.x16 / 16),
        feetY: r.feetY + 1 + (tick < r.hatUntil && idiv(tick, 6) % 2 === 0 ? 1 : 0),
        mood: "awake",
        label: "the reaper",
        variant: 0,
        shiny: false,
        heads: 1,
        cpu: 0,
        effect: null,
        sprite: true,
        me: false,
      });
    }
    // Stable sort by feet, as Rust's sort_by_key.
    return out.map((p, i) => [p, i] as const).sort((p, q) => p[0].feetY - q[0].feetY || p[1] - q[1]).map((p) => p[0]);
  }
}

export { mod };
