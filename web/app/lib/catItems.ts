// What a cat wears (`deck.yaml cat.items`): each item is drawn from the
// cat's anchors in the pose on screen, so it leans, glances and morphs with
// the cat. Accessories use solid shapes without thin dark outlines so they
// match the plump solid silhouette on both light and dark backgrounds.

import { anchors, type CatAnchors, type CatPose, type Pt } from './cat'

/** Behind the body, on the face (leaning with the features), or over the rest. */
export type CatLayer = 'back' | 'face' | 'head'

/** One shape of an item. Unset fill / stroke draw nothing. */
export interface CatPrim {
  d: string
  fill?: string
  stroke?: string
  width?: number
  opacity?: number
  transform?: string
  /** Override the item's default layer (e.g. a headband behind the ears). */
  layer?: CatLayer
}

interface Item {
  layer: CatLayer
  /** Items of one slot replace each other; face items combine freely. */
  slot?: 'top' | 'neck'
  draw: (p: CatPose, a: CatAnchors, tone: string) => CatPrim[]
}

const f = (n: number): string => n.toFixed(2)
const mix = (a: Pt, b: Pt, t: number): Pt => [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
const rot = (deg: number, [x, y]: Pt): string => `rotate(${f(deg)} ${f(x)} ${f(y)})`
/** Solid contrasting hue shifted from the cat's tone so it reads on the body
 * and on both light and dark surfaces without needing an outline. */
const accent = (tone: string, l = 0.74): string => `oklch(from ${tone} ${l} max(c, 0.14) calc(h + 150))`
const eye = (k: number): string => `color-mix(in srgb, var(--cat-eye) ${k}%, transparent)`
const ellipse = (cx: number, cy: number, rx: number, ry = rx): string =>
  `M${f(cx - rx)} ${f(cy)} a${f(rx)} ${f(ry)} 0 1 0 ${f(2 * rx)} 0 a${f(rx)} ${f(ry)} 0 1 0 ${f(-2 * rx)} 0`

const ITEMS = {
  blush: {
    layer: 'face',
    draw: (_p, a) => {
      const dx = 15.2
      const y = a.eyeY + 6.2
      return [
        {
          d: ellipse(a.faceX - dx, y, 4.0, 2.3) + ellipse(a.faceX + dx, y, 4.0, 2.3),
          fill: '#ff8ea2',
          opacity: 0.56,
        },
      ]
    },
  },
  whiskers: {
    layer: 'face',
    draw: (_p, a) => {
      const y = a.eyeY + 4.8
      const side = (s: number): string => {
        const x0 = a.faceX + s * 15.6
        const x1 = a.faceX + s * 22.6
        return `M${f(x0)} ${f(y - 1.3)} L${f(x1)} ${f(y - 2.7)} M${f(x0)} ${f(y + 1.8)} L${f(x1)} ${f(y + 2.5)}`
      }
      return [{ d: side(-1) + side(1), stroke: eye(68), width: 1.9 }]
    },
  },
  stripes: {
    layer: 'head',
    draw: (p, a, tone) => {
      const [x, y] = a.crown
      const d = [-4.6, 0, 4.6]
        .map(
          (dx) =>
            `M${f(x + dx)} ${f(y + 2.6 + Math.abs(dx) * 0.14)} L${f(x + dx * 1.03)} ${f(y + (dx ? 6.8 : 8.2))}`,
        )
        .join(' ')
      return [
        {
          d,
          stroke: `oklch(from ${tone} calc(min(l, 0.66) - 0.18) calc(c * 0.9) h)`,
          width: 2.6,
          transform: rot(p.tilt, a.crown),
        },
      ]
    },
  },
  bow: {
    layer: 'head',
    slot: 'top',
    draw: (p, a, tone) => {
      const [x, y] = mix(a.earFootR, a.earTipR, 0.22)
      const transform = `translate(${f(x - 0.6)} ${f(y + 1.4)}) rotate(${f(p.tilt + 24)})`
      return [
        {
          d:
            'M-1 0 C-3.2 -5.5 -9.4 -5.1 -9.2 0 C-9.4 5.1 -3.2 5.5 -1 0 Z ' +
            'M1 0 C3.2 -5.5 9.4 -5.1 9.2 0 C9.4 5.1 3.2 5.5 1 0 Z',
          fill: accent(tone, 0.74),
          transform,
        },
        { d: ellipse(0, 0, 2.3, 2.7), fill: accent(tone, 0.58), transform },
      ]
    },
  },
  sprout: {
    layer: 'head',
    slot: 'top',
    draw: (p, a) => {
      const [x, y] = a.crown
      const transform = rot(p.tilt, a.crown)
      const P = (dx: number, dy: number): string => `${f(x + dx)} ${f(y + dy)}`
      return [
        { d: `M${P(0, 1.5)} Q${P(0.8, -4.5)} ${P(0, -8.5)}`, stroke: '#4da167', width: 3.0, transform },
        {
          d: `M${P(-0.2, -7.8)} C${P(-2.2, -13.2)} ${P(-8.4, -12.8)} ${P(-9.2, -10.2)} C${P(-7.8, -6.8)} ${P(-3.0, -6.5)} ${P(-0.2, -7.8)} Z`,
          fill: '#65bd74',
          transform,
        },
        {
          d: `M${P(0.2, -8.2)} C${P(1.8, -14.2)} ${P(7.6, -15.0)} ${P(9.0, -12.4)} C${P(7.6, -8.6)} ${P(3.0, -7.4)} ${P(0.2, -8.2)} Z`,
          fill: '#7bd181',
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
      const base = y + 1.2
      const transform = rot(p.tilt + 7, a.crown)
      return [
        {
          d: `M${f(x - 6.8)} ${f(base)} Q${f(x)} ${f(base + 1.6)} ${f(x + 6.8)} ${f(base)} L${f(x + 1.1)} ${f(base - 12.6)} Q${f(x)} ${f(base - 14.4)} ${f(x - 1.1)} ${f(base - 12.6)} Z`,
          fill: accent(tone, 0.73),
          transform,
        },
        {
          d: `M${f(x - 4.0)} ${f(base - 5.2)} L${f(x + 3.4)} ${f(base - 7.4)}`,
          stroke: 'var(--cat-eye)',
          width: 2.0,
          opacity: 0.85,
          transform,
        },
        { d: ellipse(x, base - 14.6, 2.7), fill: '#f5c451', transform },
      ]
    },
  },
  headphones: {
    layer: 'head',
    slot: 'top',
    // headband sits behind the body so it never cuts across the ears
    draw: (p, a, tone) => {
      const l: Pt = [a.sideL[0] - 0.8, a.sideL[1] + 0.5]
      const r: Pt = [a.sideR[0] + 0.8, a.sideR[1] + 0.5]
      const top = a.crown[1] - 11.5
      const bandCol = `oklch(from ${tone} 0.56 calc(c * 0.25) h)`
      const cupCol = `oklch(from ${tone} 0.78 calc(c * 0.25) h)`
      const cup = ([x, y]: Pt): CatPrim => ({
        d: `M${f(x - 3.3)} ${f(y - 4.4)} a3.3 3.3 0 0 1 6.6 0 v8.8 a3.3 3.3 0 0 1 -6.6 0 Z`,
        fill: cupCol,
        transform: rot(p.tilt, [x, y]),
      })
      return [
        {
          layer: 'back',
          d: `M${f(l[0] - 0.5)} ${f(l[1] - 2)} C${f(l[0] - 4)} ${f(top)} ${f(r[0] + 4)} ${f(top)} ${f(r[0] + 0.5)} ${f(r[1] - 2)}`,
          stroke: bandCol,
          width: 3.8,
        },
        cup(l),
        cup(r),
      ]
    },
  },
  bowtie: {
    layer: 'head',
    slot: 'neck',
    draw: (p, a, tone) => {
      const [cx, cy] = a.chinBottom
      const transform = `translate(${f(cx)} ${f(cy - 0.6)}) rotate(${f(p.tilt)})`
      return [
        {
          d:
            'M-1 0 C-3.4 -4.6 -9.0 -4.2 -8.8 0 C-9.0 4.2 -3.4 4.6 -1 0 Z ' +
            'M1 0 C3.4 -4.6 9.0 -4.2 8.8 0 C9.0 4.2 3.4 4.6 1 0 Z',
          fill: accent(tone, 0.72),
          transform,
        },
        { d: ellipse(0, 0, 2.2, 2.5), fill: accent(tone, 0.56), transform },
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
  const out: Record<CatLayer, CatPrim[]> = { back: [], face: [], head: [] }
  if (!names.length) return out
  const a = anchors(p)
  for (const n of names) {
    const item = byName[n]
    if (!item) continue
    for (const prim of item.draw(p, a, tone)) out[prim.layer ?? item.layer].push(prim)
  }
  return out
}
