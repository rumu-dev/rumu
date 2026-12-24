<script lang="ts">
import type { CatPose } from '../../lib/cat'
export type { CatPose, CatState } from '../../lib/cat'

/** Short-lived pose handoff across mount swaps of the same live marker (e.g.
 * the waiting line handing off to ActivityRun on the first reasoning token). */
interface Handoff {
  pose: CatPose
  vel: number
  at: number
  owner: symbol
}
const HANDOFF_WINDOW = 300
const handoffs = new Map<string, Handoff>()
</script>

<script setup lang="ts">
// The mascot, driven parametrically (lib/cat.ts): each state is a pose, and a
// state change morphs from whatever is on screen to the new pose. Waiting,
// thinking and working are the loops (see poseAt), and they stop when the
// turn does. `cat` gives it a build and things to wear (lib/catItems); small
// avatars drop accessories so the silhouette stays crisp.
import { computed, onBeforeUnmount, onMounted, shallowRef, useId, watch } from 'vue'
import { catBuild } from '../../lib/assistantFace'
import {
  bodyD,
  eyesD,
  eyeWidth,
  featuresTransform,
  greetPose,
  isAnimated,
  lerpPose,
  phaseFor,
  poseAt,
  type CatState,
} from '../../lib/cat'
import { drawItems, type CatPrim } from '../../lib/catItems'
import { prefersReduced } from '../../lib/motion'
import { toneColor, type ProjectTone } from '../../lib/projectIcon'
import type { DeckCat } from '../../lib/types'

const props = withDefaults(
  defineProps<{
    state?: CatState
    /** Overrides on top of the state's pose, e.g. `{ look: 1 }`. Changes morph too. */
    pose?: Partial<CatPose>
    /** Width and height in px (square viewBox). */
    size?: number
    /** Its build and what it wears; changes morph too. */
    cat?: DeckCat
    /** Play a one-shot look-around entrance on mount. */
    greet?: boolean
    /** Key shared by consecutive mounts of the same live cat so its lean
     * continues across DOM swaps instead of snapping upright. */
    handoff?: string
  }>(),
  { state: 'idle', size: 96, greet: false },
)

/** The morph between poses; inside the 200–450 ms band, eased like ease-soft. */
const MORPH = 380
const easeSoft = (t: number): number => 1 - (1 - t) ** 4

/** Small avatars (hero 32px, menus 30px, sidebar 18px, tabs 14px) stay pure
 * silhouette + eyes; larger sizes (timeline 40px, cards 52px, editor 80px)
 * carry the assistant's accessories. */
const ITEM_MIN_SIZE = 36

const target = (t: number): CatPose => ({
  ...poseAt(props.state, t),
  ...(props.cat && catBuild(props.cat)),
  ...props.pose,
})

const owner = Symbol()
const now0 = performance.now()
const prevHandoff = props.handoff ? handoffs.get(props.handoff) : undefined
const handed = prevHandoff && now0 - prevHandoff.at < HANDOFF_WINDOW && !prefersReduced() ? prevHandoff : null

const shown = shallowRef<CatPose>(handed ? handed.pose : target(0))

/** The loops are slow sways: drawn at this pace (ms a frame), not every
 *  display frame — they run as long as a turn does. Morphs stay smooth. */
const LOOP_FRAME = 50

let reduced = false
let raf = 0
let timer = 0 // the next loop frame, waiting out LOOP_FRAME
let since = handed ? now0 - phaseFor(props.state, handed.pose, handed.vel) : now0
let from: CatPose | null = handed ? handed.pose : null
let fromAt = handed ? now0 : 0
let vel = handed ? handed.vel : 0
let prevTilt = shown.value.tilt
let prevAt = now0
let greeting = false
let greetAt = 0

function recordHandoff(now: number): void {
  if (!props.handoff) return
  if (handoffs.size > 16) {
    for (const [k, v] of handoffs) if (now - v.at > 2000) handoffs.delete(k)
  }
  handoffs.set(props.handoff, { pose: shown.value, vel, at: now, owner })
}
if (props.handoff) recordHandoff(now0)

function frame(now: number): void {
  raf = 0
  let goal = target(now - since)
  if (greeting) {
    const g = greetPose(goal, now - greetAt)
    goal = g.pose
    if (g.done) greeting = false
  }
  const p = from ? Math.min((now - fromAt) / MORPH, 1) : 1
  shown.value = from && p < 1 ? lerpPose(from, goal, easeSoft(p)) : goal
  if (p >= 1) from = null
  const dt = now - prevAt
  if (dt > 8) {
    vel = (shown.value.tilt - prevTilt) / dt
    prevTilt = shown.value.tilt
    prevAt = now
  }
  recordHandoff(now)
  if (from || greeting) raf = requestAnimationFrame(frame)
  else if (isAnimated(props.state)) timer = window.setTimeout(next, LOOP_FRAME)
}

function next(): void {
  timer = 0
  raf = requestAnimationFrame(frame)
}

/** Draw from the next frame on, unless a frame is already due sooner. */
function start(): void {
  if (raf) return
  clearTimeout(timer)
  timer = 0
  raf = requestAnimationFrame(frame)
}

function stop(): void {
  cancelAnimationFrame(raf)
  clearTimeout(timer)
  raf = 0
  timer = 0
  from = null
  greeting = false
}

function morph(restart: boolean): void {
  greeting = false
  if (reduced) {
    shown.value = target(0)
    return
  }
  const now = performance.now()
  if (restart) since = now - phaseFor(props.state, shown.value, vel)
  from = shown.value
  fromAt = now
  start()
}

watch(
  () => props.state,
  () => morph(true),
)
watch([() => props.pose, () => props.cat?.ears], () => morph(false), { deep: true })

const tone = computed(() => toneColor((props.cat?.tone ?? 'brand') as ProjectTone))
const items = computed(() =>
  props.size >= ITEM_MIN_SIZE
    ? drawItems(shown.value, props.cat?.items ?? [], tone.value)
    : { back: [] as CatPrim[], face: [] as CatPrim[], head: [] as CatPrim[] },
)

/** The body: the tone, capped in lightness where dark-theme tones get too pale
 * for the bright eyes to pop, and greyed as `grey` asks. */
const fill = computed(
  () =>
    `color-mix(in oklab, var(--ink-3) ${(shown.value.grey * 100).toFixed(1)}%, oklch(from ${tone.value} min(l, 0.66) c h))`,
)

let mq: MediaQueryList | null = null
const sync = (): void => {
  reduced = prefersReduced()
  if (reduced) {
    stop()
    shown.value = target(0)
  } else if ((from || isAnimated(props.state)) && !raf && !timer) {
    if (!from) since = performance.now()
    start()
  }
}
onMounted(() => {
  mq = window.matchMedia('(prefers-reduced-motion: reduce)')
  sync()
  if (props.greet && !reduced && !isAnimated(props.state)) {
    greeting = true
    greetAt = performance.now()
    start()
  }
  mq.addEventListener('change', sync)
})
onBeforeUnmount(() => {
  if (props.handoff && handoffs.get(props.handoff)?.owner === owner) {
    recordHandoff(performance.now())
  }
  stop()
  mq?.removeEventListener('change', sync)
})

const spinGradId = `cat-spin-${useId()}`
/** 182° clockwise arc (radius 8.5, centered at origin) with a soft fading tail. */
const SPINNER_ARC = 'M-8.49 0.30 A8.5 8.5 0 1 1 8.5 0'

const faceOpacity = computed(() => Math.max(0, Math.min(1, 1 - shown.value.spinner * 1.45)))
const faceTransform = computed(() => {
  const base = featuresTransform(shown.value)
  if (shown.value.spinner <= 0.001) return base
  const scale = (1 - 0.28 * shown.value.spinner).toFixed(3)
  return `${base} translate(32 36.2) scale(${scale}) translate(-32 -36.2)`
})
const spinOpacity = computed(() => Math.max(0, Math.min(1, (shown.value.spinner - 0.18) / 0.82)))
const spinTransform = computed(
  () => `translate(32 36.5) scale(${(0.68 + 0.32 * shown.value.spinner).toFixed(3)})`,
)
const greyFilter = computed(() =>
  shown.value.grey > 0.01 ? { filter: `grayscale(${shown.value.grey.toFixed(2)})` } : undefined,
)

const ROUND = { fill: 'none', 'stroke-linecap': 'round', 'stroke-linejoin': 'round' } as const

const prim = (s: CatPrim) => ({
  ...ROUND,
  d: s.d,
  fill: s.fill ?? 'none',
  stroke: s.stroke,
  'stroke-width': s.width,
  opacity: s.opacity,
  transform: s.transform,
})
</script>

<template>
  <svg :width="size" :height="size" viewBox="2 2 60 60" aria-hidden="true" class="block overflow-visible">
    <defs v-if="shown.spinner > 0.01">
      <linearGradient :id="spinGradId" gradientUnits="userSpaceOnUse" x1="8.5" y1="0" x2="-8.5" y2="0">
        <stop offset="0%" stop-color="var(--cat-eye)" stop-opacity="1" />
        <stop offset="25%" stop-color="var(--cat-eye)" stop-opacity="0.84" />
        <stop offset="58%" stop-color="var(--cat-eye)" stop-opacity="0.4" />
        <stop offset="86%" stop-color="var(--cat-eye)" stop-opacity="0.1" />
        <stop offset="100%" stop-color="var(--cat-eye)" stop-opacity="0" />
      </linearGradient>
    </defs>

    <g v-if="items.back.length" :style="greyFilter">
      <path v-for="(s, i) in items.back" :key="`b${i}`" v-bind="prim(s)" />
    </g>
    <path :d="bodyD(shown)" :fill="fill" />

    <g v-if="faceOpacity > 0.001" :transform="faceTransform" :opacity="faceOpacity">
      <path v-bind="ROUND" :d="eyesD(shown)" stroke="var(--cat-eye)" :stroke-width="eyeWidth(shown)" />
      <path v-for="(s, i) in items.face" :key="`f${i}`" v-bind="prim(s)" />
    </g>

    <g v-if="shown.spinner > 0.01" :opacity="spinOpacity" :transform="spinTransform">
      <circle cx="0" cy="0" r="8.5" fill="none" stroke="var(--cat-eye)" stroke-width="4" opacity="0.16" />
      <path
        :d="SPINNER_ARC"
        fill="none"
        :stroke="`url(#${spinGradId})`"
        stroke-width="4.2"
        stroke-linecap="round"
        class="cat-spin"
      />
    </g>

    <g v-if="items.head.length" :style="greyFilter">
      <path v-for="(s, i) in items.head" :key="`h${i}`" v-bind="prim(s)" />
    </g>

    <!-- the stamp lands: it shrinks onto the cat as it inks in -->
    <g
      v-if="shown.stamp > 0.01"
      :transform="`rotate(-14 50 48) translate(50 48) scale(${1.3 - 0.3 * shown.stamp}) translate(-50 -48)`"
      :opacity="0.9 * shown.stamp"
    >
      <rect
        x="41"
        y="42"
        width="18"
        height="11"
        rx="2.5"
        fill="none"
        stroke="var(--danger)"
        stroke-width="2.2"
      />
      <path d="M45 47.5 H55" stroke="var(--danger)" stroke-width="2.2" stroke-linecap="round" />
    </g>
  </svg>
</template>

<style scoped>
.cat-spin {
  transform-origin: 0 0;
  animation: cat-spin 1.8s linear infinite;
}

@keyframes cat-spin {
  to {
    transform: rotate(360deg);
  }
}
</style>
