// Parametric mascot drawing: one plump solid cat silhouette in the assistant's
// tone with high-contrast eyes on it, so it reads on any background without a
// container tile. Each CatState is a preset CatPose; every path keeps the same
// commands for any pose, so two poses blend by plain lerp and the drawing morphs.

export type CatState = 'idle' | 'waiting' | 'thinking' | 'working' | 'done' | 'blocked' | 'offline'

export interface CatPose {
  /** Ears, each side: -1 flattened and turned out, 0 at rest, 1 perked. */
  earL: number
  earR: number
  /** -1…1: both ears bend that way, tips swinging about their feet. Runs on
   * its own faster beat, independent of the glance. */
  earSway: number
  /** -1…1: the face slides that way and the head turns a little after it. */
  look: number
  /** Head lean in degrees, + to the right, about the lower cheek center. */
  tilt: number
  /** 1 a vertical pill, 0.45 a round dot, 0 a short horizontal line. */
  open: number
  /** Bends the closed eye: 1 a happy hump (^), -1 a sleepy ‿. */
  arc: number
  /** 0…1: folds the eyes into a squeezed > <. */
  squint: number
  /** Nudges the eyes up (-) or down (+). */
  eyeY: number
  /** 0 the cat's tone, 1 grey all over. */
  grey: number
  /** 0…1: replaces the face (eyes and face items) with a reconnecting spinner. */
  spinner: number
  /** 0…1: the hook's rubber stamp. */
  stamp: number
  /** Ear size, kept across states: -1 small round ears, 1 tall pointed ones. */
  ears: number
}

const REST: CatPose = {
  earL: 0,
  earR: 0,
  earSway: 0,
  look: 0,
  tilt: 0,
  open: 1,
  arc: 0,
  squint: 0,
  eyeY: 0,
  grey: 0,
  spinner: 0,
  stamp: 0,
  ears: 0,
}

export const POSES: Record<CatState, CatPose> = {
  idle: REST,
  // eyes open, ears up; poseAt() looks gently side to side with occasional blinks
  waiting: { ...REST, earL: 0.45, earR: 0.45, eyeY: -0.5 },
  // eyes shut (- -); poseAt() cocks the head side to side in thought
  thinking: { ...REST, earL: 0.85, earR: 0.85, open: 0, eyeY: -0.6 },
  // eyes on the page, a touch low; poseAt() sets it reading along a line
  working: { ...REST, earL: 0.55, earR: 0.55, open: 0.85, eyeY: 1.0 },
  done: { ...REST, earL: 0.3, earR: 0.3, open: 0, arc: 1 },
  blocked: { ...REST, earL: -1, earR: -1, open: 0, squint: 1, stamp: 1 },
  offline: { ...REST, earL: -0.25, earR: -0.25, grey: 1, spinner: 1 },
}

export function lerpPose(a: CatPose, b: CatPose, t: number): CatPose {
  const out = { ...a }
  for (const k of Object.keys(a) as (keyof CatPose)[]) out[k] = a[k] + (b[k] - a[k]) * t
  return out
}

const clamp = (v: number, lo: number, hi: number): number => Math.min(Math.max(v, lo), hi)
const smooth = (x: number): number => x * x * (3 - 2 * x)
/** Inverse of `smooth(x)` for y ∈ [0, 1]. */
const invSmooth = (y: number): number => 0.5 - Math.sin(Math.asin(clamp(1 - 2 * y, -1, 1)) / 3)
/** C2-continuous S-curve (zero velocity and acceleration at both ends). */
const smoother = (x: number): number => {
  const c = Math.min(Math.max(x, 0), 1)
  return c * c * c * (c * (c * 6 - 15) + 10)
}
/** Smooth bell pulse 0 → 1 → 0 over x ∈ [0, 1] for follow-through sway. */
const pulse = (x: number): number => {
  if (x <= 0 || x >= 1) return 0
  const s = Math.sin(Math.PI * x)
  return s * s
}

/** One-shot entrance glance for the landing cat: waits briefly for the reveal,
 * smoothly turns to look away from its resting gaze, pauses, then glides back
 * into `base` with a soft mid-turn blink and gentle ear follow-through. */
export function greetPose(base: CatPose, t: number): { pose: CatPose; done: boolean } {
  const DELAY = 60
  const OUT = 260
  const HOLD = 140
  const BACK = 380
  const LAG = 40
  const END = DELAY + OUT + HOLD + BACK + LAG

  if (t <= DELAY) return { pose: base, done: false }
  if (t >= END) return { pose: base, done: true }

  // Look toward the side opposite its resting gaze (left by default).
  const dir = base.look < -0.15 ? 1 : -1

  // Weight w ∈ [0, 1]: 0 at `base`, 1 at the away glance.
  const weight = (ms: number): number => {
    if (ms <= 0) return 0
    if (ms < OUT) return smoother(ms / OUT)
    if (ms < OUT + HOLD) return 1
    if (ms < OUT + HOLD + BACK) return 1 - smoother((ms - OUT - HOLD) / BACK)
    return 0
  }

  const eyeMs = t - DELAY
  const headMs = eyeMs - LAG
  const wEye = weight(eyeMs)
  const wHead = weight(headMs)

  // Gentle ear sway trailing the turn velocity (opposite to motion direction).
  const swayOut = -dir * 0.22 * pulse(headMs / OUT)
  const swayBack = dir * 0.25 * pulse((headMs - OUT - HOLD) / BACK)

  // Soft blink around the middle of the return sweep as the eyes cross center.
  const blinkStart = OUT + HOLD + BACK * 0.24
  const blinkDur = 140
  const bq = (eyeMs - blinkStart) / blinkDur
  const blink = bq > 0 && bq < 1 ? Math.sin(Math.PI * bq) : 0

  const awayLook = dir * 0.8
  const awayTilt = clamp(base.tilt + dir * 2.5, -4, 4)
  const awayEarL = clamp(base.earL + (dir < 0 ? 0.28 : -0.22), -1, 1)
  const awayEarR = clamp(base.earR + (dir > 0 ? 0.28 : -0.22), -1, 1)

  return {
    done: false,
    pose: {
      ...base,
      look: mix(base.look, awayLook, wEye),
      eyeY: mix(base.eyeY, base.eyeY - 0.6, wEye),
      open: base.open * (1 - 0.94 * blink),
      tilt: mix(base.tilt, awayTilt, wHead),
      earL: mix(base.earL, awayEarL, wHead),
      earR: mix(base.earR, awayEarR, wHead),
      earSway: base.earSway + swayOut + swayBack,
    },
  }
}

const WAIT_SWING = { hold: 600, move: 1400, amp: 0.55, tiltPerUnit: 5.5 } as const
const THINK_SWING = { hold: 1800, move: 1100, amp: 1, tiltPerUnit: 7 } as const
const READ_TIMING = { in: 400, sweep: 1700, back: 360, hold: 300, amp: 0.7, tiltPerUnit: 3 } as const

/** The working read: the eyes drift along a line left to right, then snap
 * back to the next one, blinking on the way. `look` is -1…1 and `blink` 0…1
 * (1 shut). It starts from the centre at t = 0, so it picks up from a still
 * face without a jump. `t` in ms. */
function read(t: number): { look: number; blink: number } {
  const { in: IN, sweep: SWEEP, back: BACK, hold: HOLD, amp: AMP } = READ_TIMING
  if (t < IN) return { look: -AMP * smooth(t / IN), blink: 0 }
  const p = (t - IN) % (SWEEP + BACK + HOLD)
  if (p < SWEEP) return { look: AMP * (2 * smooth(p / SWEEP) - 1), blink: 0 }
  if (p >= SWEEP + BACK) return { look: -AMP, blink: 0 }
  const q = (p - SWEEP) / BACK
  return {
    look: AMP * (1 - 2 * smooth(q)),
    blink: Math.sin(Math.PI * clamp(1.6 * q - 0.15, 0, 1)),
  }
}

/** A swing, -amp…amp: drift left, hold, cross to the right, hold, and back.
 * It starts from the centre at t = 0, so it picks up from a still face
 * without a jump. `t` in ms. */
function swing(t: number, hold: number, move: number, amp: number): number {
  const into = move / 2
  if (t < into) return -amp * smooth(t / into)
  const p = (t - into) % (2 * (hold + move))
  const leg = p % (hold + move)
  const from = p < hold + move ? -amp : amp
  return leg < hold ? from : from - 2 * from * smooth((leg - hold) / move)
}

/** Ears bending back and forth, `amp` at most, once every `ms`. */
const sway = (t: number, ms: number, amp: number): number => amp * Math.sin((t / ms) * Math.PI * 2)

/** Whether a state keeps moving after the morph into it has settled. */
export function isAnimated(state: CatState): boolean {
  return state === 'waiting' || state === 'thinking' || state === 'working'
}

function swingPhase(hold: number, move: number, norm: number, dir: number): number {
  const into = move / 2
  if (norm <= -0.99) return into + hold * 0.35
  if (norm >= 0.99) return into + hold + move + hold * 0.35
  const y = (norm + 1) / 2
  return dir >= 0 ? into + hold + invSmooth(y) * move : into + 2 * hold + move + invSmooth(1 - y) * move
}

/** Starting phase (ms) into `state` that matches `from`'s current head lean
 * and direction, so switching between live states carries on from the side it
 * is already leaning toward instead of pulling back upright first. */
export function phaseFor(state: CatState, from: CatPose, vel: number): number {
  if (!isAnimated(state)) return 0
  if (Math.abs(from.tilt) < 0.05 && Math.abs(vel) < 0.0005) return 0
  const dir = Math.abs(vel) > 0.0005 ? Math.sign(vel) : from.tilt >= 0 ? 1 : -1
  if (state === 'waiting') {
    const maxTilt = WAIT_SWING.amp * WAIT_SWING.tiltPerUnit
    return swingPhase(WAIT_SWING.hold, WAIT_SWING.move, clamp(from.tilt / maxTilt, -1, 1), dir)
  }
  if (state === 'thinking') {
    const maxTilt = THINK_SWING.amp * THINK_SWING.tiltPerUnit
    return swingPhase(THINK_SWING.hold, THINK_SWING.move, clamp(from.tilt / maxTilt, -1, 1), dir)
  }
  const maxTilt = READ_TIMING.amp * READ_TIMING.tiltPerUnit
  const norm = clamp(from.tilt / maxTilt, -1, 1)
  if (norm >= 0.95) return READ_TIMING.in + READ_TIMING.sweep * 0.92
  if (norm <= -0.95) return READ_TIMING.in
  return READ_TIMING.in + invSmooth((norm + 1) / 2) * READ_TIMING.sweep
}

/** A state's pose `t` ms after it began. The live states move: waiting glances
 * softly side to side with occasional blinks; thinking shuts its eyes and cocks
 * its head in turn; working reads along line after line while tools run. */
export function poseAt(state: CatState, t: number): CatPose {
  const p = POSES[state]
  if (state === 'waiting') {
    const g = swing(t, WAIT_SWING.hold, WAIT_SWING.move, WAIT_SWING.amp)
    const bp = (t + 1200) % 3600
    const blink = bp < 160 ? Math.sin((Math.PI * bp) / 160) : 0
    return {
      ...p,
      open: p.open * (1 - blink),
      look: g,
      tilt: g * WAIT_SWING.tiltPerUnit,
      earSway: sway(t, 3600, 0.32),
    }
  }
  if (state === 'thinking') {
    const g = swing(t, THINK_SWING.hold, THINK_SWING.move, THINK_SWING.amp)
    return {
      ...p,
      look: 0.55 * g,
      tilt: g * THINK_SWING.tiltPerUnit,
      // the head cocks: the ear on the side it leans to drops
      earL: p.earL + 1.1 * Math.min(g, 0),
      earR: p.earR - 1.1 * Math.max(g, 0),
      earSway: sway(t, 4200, 0.25),
    }
  }
  if (state !== 'working') return p
  const { look: g, blink } = read(t)
  return {
    ...p,
    look: g,
    tilt: g * READ_TIMING.tiltPerUnit,
    open: p.open * (1 - blink),
    earL: p.earL - 0.3 * g,
    earR: p.earR + 0.3 * g,
    earSway: sway(t, 1800, 0.72),
  }
}

// ——— geometry (viewBox 2 2 60 60; body spans about x 6.5…57.5, y 10…56)

export type Pt = [number, number]
type Seg = [Pt, Pt, Pt, Pt]

const CX = 32
const HALF = 25.5
const SIDE_Y = 40.0
const BOT_Y = 56.0
const Y_TOP = 16.8
const RISE = 0.5
const TIP = 0.34

const EYE_Y = 36.2
const EYE_DX = 8.6

/** How far a full glance moves the face, the ears and the crown. */
const FACE_SHIFT = 3.2
const EAR_SHIFT = 2.0
const CROWN_SHIFT = 2.2
/** How far a full sway bends an ear tip sideways, how much of it the foot
 * takes, and how much the tip turns, so the ear swings from its base
 * instead of sliding. */
const EAR_SWAY = 2.4
const EAR_SWAY_ROOT = 0.3
const EAR_SWAY_TILT = 8
/** The head leans about the lower cheek center. */
const PIVOT: Pt = [CX, 42]

// left ear, flattened / at rest / perked: tip, inner foot, splay (deg out from upright)
const EAR_FLAT = { T: [10.6, 15.0], B: [22.6, 17.6], splay: 46 }
const EAR_REST = { T: [13.8, 11.0], B: [24.0, 17.0], splay: 31 }
const EAR_PERK = { T: [14.5, 8.6], B: [24.2, 16.8], splay: 22 }

const mix = (a: number, b: number, t: number): number => a + (b - a) * t
const mixPt = (a: readonly number[], b: readonly number[], t: number): Pt => [
  mix(a[0]!, b[0]!, t),
  mix(a[1]!, b[1]!, t),
]

function ear(v: number): { T: Pt; B: Pt; splay: number } {
  const [a, b, t] = v < 0 ? [EAR_REST, EAR_FLAT, -v] : [EAR_REST, EAR_PERK, v]
  return { T: mixPt(a.T, b.T, t), B: mixPt(a.B, b.B, t), splay: mix(a.splay, b.splay, t) }
}

/** How much a full `ears` grows them. */
const EAR_GROW = 0.28

const dist = (a: Pt, b: Pt): number => Math.hypot(b[0] - a[0], b[1] - a[1])

function unit(x: number, y: number): Pt {
  const n = Math.hypot(x, y)
  return [x / n, y / n]
}

/** Rotates p about PIVOT, clockwise on screen for positive degrees. */
function lean([x, y]: Pt, deg: number): Pt {
  const a = (deg * Math.PI) / 180
  const c = Math.cos(a)
  const s = Math.sin(a)
  const dx = x - PIVOT[0]
  const dy = y - PIVOT[1]
  return [PIVOT[0] + c * dx - s * dy, PIVOT[1] + s * dx + c * dy]
}

/** Cubic a → b leaving along da and arriving along db, handles la and lb long. */
function seg(a: Pt, da: Pt, la: number, b: Pt, db: Pt, lb: number): Seg {
  return [a, [a[0] + da[0] * la, a[1] + da[1] * la], [b[0] - db[0] * lb, b[1] - db[1] * lb], b]
}

function split([a, b, c, d]: Seg): [Seg, Seg] {
  const ab = mixPt(a, b, 0.5)
  const bc = mixPt(b, c, 0.5)
  const cd = mixPt(c, d, 0.5)
  const abc = mixPt(ab, bc, 0.5)
  const bcd = mixPt(bc, cd, 0.5)
  const m = mixPt(abc, bcd, 0.5)
  return [
    [a, ab, abc, m],
    [m, bcd, cd, d],
  ]
}

/** One half of the outline, drawn as the left half: from the cheek up the
 * side, over the ear tip T to its inner foot B, then the head arcs over to
 * the crown C, where it runs flat. */
function half(P: Pt, T: Pt, B: Pt, splay: number, C: Pt): Seg[] {
  const sp = (splay * Math.PI) / 180
  const dT: Pt = [Math.cos(sp), -Math.sin(sp)]
  const slope = (2 * (B[1] - C[1])) / (C[0] - B[0])
  const dB = unit(1, -slope)
  const k = (C[0] - B[0]) / 3
  const outer = seg(P, [0, -1], RISE * dist(P, T), T, dT, TIP * dist(P, T) * 0.5)
  return [
    ...split(outer),
    seg(T, dT, TIP * dist(T, B), B, dB, 0.42 * dist(T, B)),
    [B, [B[0] + k, B[1] - slope * k], [C[0] - k, C[1]], C],
  ]
}

const f = (n: number): string => n.toFixed(2)
const cmd = ([, c1, c2, b]: Seg): string =>
  `C${f(c1[0])} ${f(c1[1])} ${f(c2[0])} ${f(c2[1])} ${f(b[0])} ${f(b[1])}`
const flip = (p: Pt): Pt => [2 * CX - p[0], p[1]]

/** The head's segments, cheek to cheek. The right half is built mirrored
 * (where look, tilt and the ear sway flip sign), so a turn or a lean, which
 * break the symmetry, still keep every join smooth. */
function head(p: CatPose): Seg[] {
  const side = (v: number, look: number, tilt: number, sway: number): Seg[] => {
    const e = ear(v)
    // bigger ears grow from the foot
    const B: Pt = [e.B[0], e.B[1]]
    const grow = 1 + EAR_GROW * p.ears
    const T: Pt = [B[0] + (e.T[0] - B[0]) * grow, B[1] + (e.T[1] - B[1]) * grow]
    /** The tip takes the full sway, the foot only `EAR_SWAY_ROOT` of it, and
     * the tip turns with it: the ear swings from its base instead of sliding. */
    const shift = (q: Pt, k: number): Pt => lean([q[0] + look * EAR_SHIFT + sway * EAR_SWAY * k, q[1]], tilt)
    const crown = lean([CX + look * CROWN_SHIFT, Y_TOP], tilt)
    const P = lean([CX - HALF, SIDE_Y], tilt)
    const splay = e.splay - tilt - sway * EAR_SWAY_TILT
    return half(P, shift(T, 1), shift(B, EAR_SWAY_ROOT), splay, crown)
  }
  const left = side(p.earL, p.look, p.tilt, p.earSway)
  const right = side(p.earR, -p.look, -p.tilt, -p.earSway)
  return [...left, ...right.reverse().map(([a, b, c, d]): Seg => [flip(d), flip(c), flip(b), flip(a)])]
}

/** The cat's solid body: the head closed by a plump rounded bottom. */
export function bodyD(p: CatPose): string {
  const s = head(p)
  const L = lean([CX - HALF, SIDE_Y], p.tilt)
  const B = lean([CX, BOT_Y], p.tilt)
  const cR1 = lean([CX + HALF, BOT_Y - 2.6], p.tilt)
  const cR2 = lean([CX + HALF - 7.8, BOT_Y], p.tilt)
  const cL1 = lean([CX - HALF + 7.8, BOT_Y], p.tilt)
  const cL2 = lean([CX - HALF, BOT_Y - 2.6], p.tilt)
  return (
    `M${f(L[0])} ${f(L[1])} ${s.map(cmd).join(' ')} ` +
    `C${f(cR1[0])} ${f(cR1[1])} ${f(cR2[0])} ${f(cR2[1])} ${f(B[0])} ${f(B[1])} ` +
    `C${f(cL1[0])} ${f(cL1[1])} ${f(cL2[0])} ${f(cL2[1])} ${f(L[0])} ${f(L[1])} Z`
  )
}

/** Eyes and face items lean with the head; apply this to the group holding them. */
export function featuresTransform(p: CatPose): string {
  return `rotate(${f(p.tilt)} ${PIVOT[0]} ${PIVOT[1]})`
}

const K = 0.5523 // cubic handle length for a quarter circle
const EYE_W = 4.3 // half the closed line's length
const PILL_H = 2.4 // half the vertical pill's straight segment
const BLINK_MID = 0.45 // open value where a vertical pill passes through a round dot

/** Both eyes as one path. Each eye is two cubics: open = vertical pill
 * (round-capped vertical stroke), shrinking through a round dot at BLINK_MID
 * into a horizontal line, a happy ^ hump, a sleepy ‿ or a > < squint without
 * rotating diagonally mid-blink. */
export function eyesD(p: CatPose): string {
  const y = EYE_Y + p.eyeY
  const x0 = CX + p.look * FACE_SHIFT
  const s = (pt: Pt): string => `${f(pt[0])} ${f(pt[1])}`
  const pillT = Math.max(0, (p.open - BLINK_MID) / (1 - BLINK_MID))
  const shutT = Math.max(0, (BLINK_MID - p.open) / BLINK_MID)

  return [-1, 1]
    .map((side) => {
      const x = x0 + side * EYE_DX
      const dir = -side // which way the > < points: toward the nose

      const ph = PILL_H * pillT
      const pill: Pt[] = [
        [x, y - ph],
        [x, y - (ph * 2) / 3],
        [x, y - ph / 3],
        [x, y],
        [x, y + ph / 3],
        [x, y + (ph * 2) / 3],
        [x, y + ph],
      ]

      const w = Math.max(EYE_W * shutT, 0.01)
      const h = p.arc * w * 1.15
      const L: Pt = [x - w, y + h / 2]
      const M: Pt = [x, y - h / 2]
      const R: Pt = [x + w, y + h / 2]
      const round: Pt[] = [
        L,
        [x - w, y + h / 2 - K * h],
        [x - K * w, y - h / 2],
        M,
        [x + K * w, y - h / 2],
        [x + w, y + h / 2 - K * h],
        R,
      ]

      const base = pillT > 0 ? pill : round

      // > <: both ends pulled back from the nose, the middle pushed toward it
      const A: Pt = [x - 3.8 * dir, y - 3.6]
      const V: Pt = [x + 2.8 * dir, y]
      const Z: Pt = [x - 3.8 * dir, y + 3.6]
      const fold: Pt[] = [
        A,
        mixPt(A, V, 1 / 3),
        mixPt(A, V, 2 / 3),
        V,
        mixPt(V, Z, 1 / 3),
        mixPt(V, Z, 2 / 3),
        Z,
      ]
      // the right eye runs toward its nose side first, so its fold is mirrored
      const to = side < 0 ? fold : [...fold].reverse()
      const q = base.map((pt, i) => mixPt(pt, to[i]!, p.squint))
      return `M${s(q[0]!)} C${s(q[1]!)} ${s(q[2]!)} ${s(q[3]!)} C${s(q[4]!)} ${s(q[5]!)} ${s(q[6]!)}`
    })
    .join(' ')
}

/** Pill → line: the stroke thins as the eye closes, a little more when squeezed. */
export function eyeWidth(p: CatPose): number {
  const shutT = Math.max(0, (BLINK_MID - p.open) / BLINK_MID)
  return mix(mix(6.0, 4.0, shutT), 3.8, p.squint)
}

/** Where things sit on the cat, for what it wears (lib/catItems). The
 * outline's points already lean with the head; the face's do not (they go in
 * the features group). */
export interface CatAnchors {
  crown: Pt
  earTipL: Pt
  earTipR: Pt
  earFootL: Pt
  earFootR: Pt
  /** On each side of the head, around cheek/temple height. */
  sideL: Pt
  sideR: Pt
  /** The face's middle after the glance. */
  faceX: number
  /** The eye line, at rest and as the eyes are now. */
  eyeY: number
  eyeYNow: number
  /** Lowest point of the chin, leaning with the head. */
  chinBottom: Pt
}

function at([a, b, c, d]: Seg, t: number): Pt {
  const u = 1 - t
  const w = [u * u * u, 3 * u * u * t, 3 * u * t * t, t * t * t] as const
  return [
    w[0] * a[0] + w[1] * b[0] + w[2] * c[0] + w[3] * d[0],
    w[0] * a[1] + w[1] * b[1] + w[2] * c[1] + w[3] * d[1],
  ]
}

export function anchors(p: CatPose): CatAnchors {
  // left: cheek → mid, mid → tip, tip → foot, foot → crown; the right mirrors it
  const s = head(p)
  return {
    crown: s[3]![3],
    earTipL: s[1]![3],
    earFootL: s[2]![3],
    earFootR: s[4]![3],
    earTipR: s[5]![3],
    sideL: at(s[0]!, 0.15),
    sideR: at(s[7]!, 0.85),
    faceX: CX + p.look * FACE_SHIFT,
    eyeY: EYE_Y,
    eyeYNow: EYE_Y + p.eyeY,
    chinBottom: lean([CX, BOT_Y], p.tilt),
  }
}
