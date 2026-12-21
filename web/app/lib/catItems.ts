// What a cat wears (`deck.yaml cat.items`): each item is drawn from the
// cat's anchors in the pose on screen, so it leans, glances and morphs with
// the cat. They sit on a solid body with bright eyes: face line items match
// `--cat-eye`, colored items use a soft highlight fill with a deeper outline
// of their tone so they still show on a body of the same tone.

import { anchors, eyeDx, faceSpread, type CatAnchors, type CatPose, type Pt } from './cat'

/** One shape of an item. Unset fill / stroke draw nothing. */
export interface CatPrim {
  d: string
  fill?: string
  stroke?: string
  width?: number
  transform?: string
  /** A class on the path (the blush is see-through). */
  class?: string
}

/** On the face (leaning with the features), or over the rest of the cat. */
export type CatLayer = 'face' | 'head'

interface Item {
  layer: CatLayer
  /** Items of one slot replace each other; face items combine freely. */
  slot?: 'top' | 'neck'
  draw: (p: CatPose, a: CatAnchors, tone: string) => CatPrim[]
}

const f = (n: number): string => n.toFixed(2)
const mix = (a: Pt, b: Pt, t: number): Pt => [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
const rot = (deg: number, [x, y]: Pt): string => `rotate(${f(deg)} ${f(x)} ${f(y)})`
const soft = (tone: string, k = 28): string => `color-mix(in oklab, ${tone} ${k}%, white)`
const deep = (tone: string): string => `color-mix(in oklab, ${tone} 60%, var(--cat-ink))`
const eye = (k: number): string => `color-mix(in srgb, var(--cat-eye) ${k}%, transparent)`
const ink = (k: number): string => `color-mix(in srgb, var(--cat-ink) ${k}%, transparent)`
const ellipse = (cx: number, cy: number, rx: number, ry = rx): string =>
  `M${f(cx - rx)} ${f(cy)} a${f(rx)} ${f(ry)} 0 1 0 ${f(2 * rx)} 0 a${f(rx)} ${f(ry)} 0 1 0 ${f(-2 * rx)} 0`

const ITEMS = {
  blush: {
    layer: 'face',
    draw: (p, a) => {
      const dx = 15.2 * faceSpread(p)
      const y = a.eyeY + 6.4
      return [
        {
          d: ellipse(a.faceX - dx, y, 3.6, 2.0) + ellipse(a.faceX + dx, y, 3.6, 2.0),
          fill: 'color-mix(in oklab, var(--danger) 75%, var(--cat-ink))',
          class: 'cat-blush',
        },
      ]
    },
  },
  whiskers: {
    layer: 'face',
    draw: (p, a) => {
      const k = faceSpread(p)
      const y = a.eyeY + 4.8
      const side = (s: number): string => {
        const x0 = a.faceX + s * 15.5 * k
        const x1 = a.faceX + s * 22.5 * k
        return `M${f(x0)} ${f(y - 1.2)} L${f(x1)} ${f(y - 2.8)} M${f(x0)} ${f(y + 1.6)} L${f(x1)} ${f(y + 2.4)}`
      }
      return [{ d: side(-1) + side(1), stroke: eye(62), width: 1.7 }]
    },
  },
  glasses: {
    layer: 'face',
    // the frames sit on the face; the eyes move behind them
    draw: (p, a) => {
      const r = 6.8 + 0.5 * Math.min(p.wide, 0)
      const dx = eyeDx(p)
      const y = a.eyeY + 0.3 * p.eyeY
      const l = a.faceX - dx
      const rr = a.faceX + dx
      const bridge = `M${f(l + r)} ${f(y - 0.5)} Q${f(a.faceX)} ${f(y - 2.4)} ${f(rr - r)} ${f(y - 0.5)}`
      return [{ d: ellipse(l, y, r) + ellipse(rr, y, r) + bridge, stroke: eye(86), width: 1.8 }]
    },
  },
  stripes: {
    layer: 'head',
    draw: (p, a) => {
      const [x, y] = a.crown
      const d = [-4.5, 0, 4.5]
        .map(
          (dx) =>
            `M${f(x + dx)} ${f(y + 3 + Math.abs(dx) * 0.15)} L${f(x + dx * 1.04)} ${f(y + (dx ? 6.8 : 8.0))}`,
        )
        .join(' ')
      return [{ d, stroke: ink(26), width: 2.3, transform: rot(p.tilt, a.crown) }]
    },
  },
  bow: {
    layer: 'head',
    slot: 'top',
    draw: (p, a, tone) => {
      const [x, y] = mix(a.earFootR, a.earTipR, 0.25)
      const transform = `translate(${f(x - 0.5)} ${f(y + 1.2)}) rotate(${f(p.tilt + 22)})`
      return [
        {
          d: 'M0 0 C-2.2 -4.8 -7 -4 -6.6 0 C-7 4 -2.2 4.8 0 0 Z M0 0 C2.2 -4.8 7 -4 6.6 0 C7 4 2.2 4.8 0 0 Z',
          fill: soft(tone),
          stroke: deep(tone),
          width: 1.7,
          transform,
        },
        { d: ellipse(0, 0, 1.7), fill: deep(tone), transform },
      ]
    },
  },
  sprout: {
    layer: 'head',
    slot: 'top',
    draw: (p, a) => {
      const [x, y] = a.crown
      const transform = rot(p.tilt, a.crown)
      const leaf = soft('var(--pine)', 34)
      const stem = deep('var(--pine)')
      const P = (dx: number, dy: number): string => `${f(x + dx)} ${f(y + dy)}`
      return [
        { d: `M${P(0, -1)} Q${P(0.6, -5)} ${P(0, -8.5)}`, stroke: stem, width: 2.1, transform },
        {
          d:
            `M${P(0, -8)} C${P(-1.8, -11.5)} ${P(-6, -11)} ${P(-6.6, -9.8)} C${P(-5.5, -7.6)} ${P(-2.2, -7.2)} ${P(0, -8)} Z ` +
            `M${P(0, -8)} C${P(1.5, -12)} ${P(5, -12.6)} ${P(6.2, -11.5)} C${P(5.2, -9)} ${P(2.2, -8)} ${P(0, -8)} Z`,
          fill: leaf,
          stroke: stem,
          width: 1.8,
          transform,
        },
      ]
    },
  },
  hat: {
    layer: 'head',
    slot: 'top',
    draw: (p, a, tone) => {
      const [x, y] = a.crown
      const base = y - 1.5
      const transform = rot(p.tilt + 8, a.crown)
      return [
        {
          d: `M${f(x - 5.5)} ${f(base)} L${f(x)} ${f(base - 11.8)} L${f(x + 5.5)} ${f(base)} Z`,
          fill: soft(tone, 25),
          stroke: deep(tone),
          width: 1.8,
          transform,
        },
        {
          d: `M${f(x - 2.8)} ${f(base - 5.8)} L${f(x + 2.8)} ${f(base - 3.8)}`,
          stroke: deep(tone),
          width: 1.7,
          transform,
        },
        { d: ellipse(x, base - 12.8, 1.8), fill: deep(tone), transform },
      ]
    },
  },
  headphones: {
    layer: 'head',
    slot: 'top',
    draw: (p, a, tone) => {
      const l: Pt = [a.sideL[0] - 1.4, a.sideL[1]]
      const r: Pt = [a.sideR[0] + 1.4, a.sideR[1]]
      const top = a.crown[1] - 10
      const cup = ([x, y]: Pt): CatPrim => ({
        d: `M${f(x - 2.8)} ${f(y - 3.2)} a2.8 2.8 0 0 1 5.6 0 v6.4 a2.8 2.8 0 0 1 -5.6 0 Z`,
        fill: deep(tone),
        stroke: deep(tone),
        width: 1.8,
        transform: rot(p.tilt, [x, y]),
      })
      return [
        {
          d: `M${f(l[0])} ${f(l[1] - 4)} C${f(l[0] - 2)} ${f(top)} ${f(r[0] + 2)} ${f(top)} ${f(r[0])} ${f(r[1] - 4)}`,
          stroke: deep(tone),
          width: 2.6,
        },
        cup(l),
        cup(r),
      ]
    },
  },
  bell: {
    layer: 'head',
    slot: 'neck',
    // no collar: the bell hangs from the chin's edge on its own
    draw: (_p, a) => {
      const [cx, cy] = a.chinBottom
      const y = cy + 0.5
      return [
        { d: ellipse(cx, y, 3.8), fill: soft('var(--warn)', 70), stroke: deep('var(--warn)'), width: 1.5 },
        { d: `M${f(cx - 2)} ${f(y + 0.9)} H${f(cx + 2)}`, stroke: deep('var(--warn)'), width: 1.3 },
      ]
    },
  },
} satisfies Record<string, Item>

export type CatItem = keyof typeof ITEMS
const byName: Record<string, Item | undefined> = ITEMS

/** Every item, in the order the picker shows them. */
export const CAT_ITEMS = Object.keys(ITEMS) as CatItem[]

/** The slot an item fills, if it shares one. */
export const itemSlot = (name: string): string | undefined => byName[name]?.slot

/** The items of `names` drawn for pose `p`, by layer. Unknown names are skipped. */
export function drawItems(p: CatPose, names: readonly string[], tone: string): Record<CatLayer, CatPrim[]> {
  const out: Record<CatLayer, CatPrim[]> = { face: [], head: [] }
  if (!names.length) return out
  const a = anchors(p)
  for (const n of names) {
    const item = byName[n]
    if (item) out[item.layer].push(...item.draw(p, a, tone))
  }
  return out
}
