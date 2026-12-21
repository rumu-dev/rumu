<script setup lang="ts">
// A zoomable, pannable image stage shared by the artifact panel and the
// lightbox. Supports two-finger pinch (anchored at the midpoint, with
// simultaneous pan), double-tap / double-click zoom, single-pointer pan while
// zoomed, mouse-wheel / trackpad pinch zoom, and quiet floating +/-/reset
// controls. Keeps `touch-action: none` on the stage so mobile pinch works
// even when the app viewport sets `maximum-scale=1`.
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { t } from '../../i18n'
import Icon from './Icon.vue'

const props = withDefaults(
  defineProps<{
    src: string
    alt: string
    /** Max-size framing classes for the resting 1× image (replaced by Lightbox to clear its header/controls). */
    frameClass?: string
    imgClass?: string
    /** Dark-scrim styling for the floating zoom pill (used in the lightbox). */
    dark?: boolean
    /** Emit `backdrop-click` when tapping empty stage area outside the image at 1×. */
    backdropClose?: boolean
  }>(),
  {
    frameClass:
      'max-h-[calc(100%-3.5rem)] max-w-[calc(100%-2rem)] sm:max-h-[calc(100%-4.5rem)] sm:max-w-[calc(100%-3rem)]',
    imgClass: '',
    dark: false,
    backdropClose: false,
  },
)

const emit = defineEmits<{
  error: [event: Event]
  backdropClick: []
}>()

const STEP = 1.5
const MIN_PINCH_SCALE = 0.85
const MOVE_THRESHOLD = 6
const DOUBLE_TAP_MS = 300
const DOUBLE_TAP_PX = 36

const stageEl = ref<HTMLElement | null>(null)
const imgEl = ref<HTMLImageElement | null>(null)

const scale = ref(1)
const tx = ref(0)
const ty = ref(0)
const animating = ref(false)
const loaded = ref(false)
const dragging = ref(false)
const nativeRatio = ref(1)

const maxScale = computed(() => Math.max(8, Math.min(20, nativeRatio.value * 2)))

const imgStyle = computed(() => ({
  transform: `translate3d(${tx.value}px, ${ty.value}px, 0) scale(${scale.value})`,
}))

const stageCursor = computed(() => {
  if (scale.value <= 1.01) return ''
  return dragging.value ? 'cursor-grabbing' : 'cursor-grab'
})

function clamp(v: number, lo: number, hi: number): number {
  return Math.max(lo, Math.min(hi, v))
}

function measureNative(): void {
  const img = imgEl.value
  if (!img) return
  if (img.naturalWidth > 0 && img.naturalHeight > 0 && img.offsetWidth > 0 && img.offsetHeight > 0) {
    nativeRatio.value = Math.max(img.naturalWidth / img.offsetWidth, img.naturalHeight / img.offsetHeight)
  } else {
    nativeRatio.value = 1
  }
}

function clampTranslation(nextScale: number, nextTx: number, nextTy: number): [number, number] {
  const stage = stageEl.value
  const img = imgEl.value
  if (!stage || !img || nextScale <= 1) return [0, 0]
  const maxX = Math.max(0, (img.offsetWidth * nextScale - stage.clientWidth) / 2)
  const maxY = Math.max(0, (img.offsetHeight * nextScale - stage.clientHeight) / 2)
  return [clamp(nextTx, -maxX, maxX), clamp(nextTy, -maxY, maxY)]
}

function stageCenter(): [number, number] {
  const rect = stageEl.value!.getBoundingClientRect()
  return [rect.left + rect.width / 2, rect.top + rect.height / 2]
}

function zoomTo(target: number, clientX: number, clientY: number, animate: boolean): void {
  const stage = stageEl.value
  if (!stage) return
  const nextScale = clamp(target, 1, maxScale.value)
  animating.value = animate
  if (nextScale <= 1.005) {
    scale.value = 1
    tx.value = 0
    ty.value = 0
    return
  }
  const [cx, cy] = stageCenter()
  const fx = clientX - cx
  const fy = clientY - cy
  const ratio = nextScale / scale.value
  const rawTx = fx - ratio * (fx - tx.value)
  const rawTy = fy - ratio * (fy - ty.value)
  const [clampedTx, clampedTy] = clampTranslation(nextScale, rawTx, rawTy)
  scale.value = nextScale
  tx.value = clampedTx
  ty.value = clampedTy
}

function zoomBy(factor: number): void {
  const stage = stageEl.value
  if (!stage) return
  const [cx, cy] = stageCenter()
  zoomTo(scale.value * factor, cx, cy, true)
}

function reset(animate = false): void {
  animating.value = animate
  scale.value = 1
  tx.value = 0
  ty.value = 0
}

function toggleDoubleTap(clientX: number, clientY: number): void {
  if (scale.value > 1.05) {
    reset(true)
  } else {
    measureNative()
    const target = Math.min(maxScale.value, Math.max(2.5, Math.min(4, nativeRatio.value)))
    zoomTo(target, clientX, clientY, true)
  }
}

// ---- pointer tracking (single-finger pan, two-finger pinch, double-tap) ----

interface Pt {
  x: number
  y: number
}

const pointers = new Map<number, Pt>()
let downPos: Pt | null = null
let downOnBackdrop = false
let moved = false
let gestureUsed = false
let lastTap: { time: number; x: number; y: number } | null = null

function pairGeometry(): { dist: number; mid: Pt } | null {
  if (pointers.size < 2) return null
  const it = pointers.values()
  const a = it.next().value as Pt
  const b = it.next().value as Pt
  return {
    dist: Math.hypot(b.x - a.x, b.y - a.y),
    mid: { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 },
  }
}

function onPointerDown(e: PointerEvent): void {
  if (e.pointerType === 'mouse' && e.button !== 0) return
  const stage = stageEl.value
  if (!stage) return
  const targetIsStage = e.target === stage
  try {
    stage.setPointerCapture(e.pointerId)
  } catch {
    // synthetic or already-released pointer
  }
  animating.value = false
  pointers.set(e.pointerId, { x: e.clientX, y: e.clientY })
  if (pointers.size === 1) {
    downPos = { x: e.clientX, y: e.clientY }
    downOnBackdrop = targetIsStage
    moved = false
    gestureUsed = false
    dragging.value = scale.value > 1.01
  } else {
    downOnBackdrop = false
    gestureUsed = true
    lastTap = null
    dragging.value = false
  }
}

function onPointerMove(e: PointerEvent): void {
  const prev = pointers.get(e.pointerId)
  if (!prev) return

  if (pointers.size === 1) {
    const dx = e.clientX - prev.x
    const dy = e.clientY - prev.y
    prev.x = e.clientX
    prev.y = e.clientY
    if (!moved && downPos && Math.hypot(e.clientX - downPos.x, e.clientY - downPos.y) > MOVE_THRESHOLD) {
      moved = true
      lastTap = null
    }
    if (scale.value > 1.01) {
      const [clampedTx, clampedTy] = clampTranslation(scale.value, tx.value + dx, ty.value + dy)
      tx.value = clampedTx
      ty.value = clampedTy
    }
    return
  }

  const before = pairGeometry()
  prev.x = e.clientX
  prev.y = e.clientY
  const after = pairGeometry()
  if (!before || !after || before.dist <= 1 || after.dist <= 1 || !stageEl.value) return

  const nextScale = clamp(scale.value * (after.dist / before.dist), MIN_PINCH_SCALE, maxScale.value)
  const [cx, cy] = stageCenter()
  const fx0 = before.mid.x - cx
  const fy0 = before.mid.y - cy
  const fx1 = after.mid.x - cx
  const fy1 = after.mid.y - cy
  const ratio = nextScale / scale.value
  const rawTx = fx1 - ratio * (fx0 - tx.value)
  const rawTy = fy1 - ratio * (fy0 - ty.value)
  const [clampedTx, clampedTy] = clampTranslation(nextScale, rawTx, rawTy)
  scale.value = nextScale
  tx.value = clampedTx
  ty.value = clampedTy
}

function onPointerUp(e: PointerEvent): void {
  if (!pointers.has(e.pointerId)) return
  pointers.delete(e.pointerId)
  try {
    stageEl.value?.releasePointerCapture(e.pointerId)
  } catch {
    // already released
  }

  if (pointers.size === 1) {
    dragging.value = scale.value > 1.01
    return
  }

  if (pointers.size > 0) return

  dragging.value = false
  downPos = null

  if (scale.value < 1.02) {
    if (scale.value !== 1 || tx.value !== 0 || ty.value !== 0) {
      reset(true)
    }
  }

  if (e.type !== 'pointerup' || moved || gestureUsed) return

  if (props.backdropClose && downOnBackdrop && scale.value <= 1.02) {
    lastTap = null
    emit('backdropClick')
    return
  }

  const now = performance.now()
  if (
    lastTap &&
    now - lastTap.time < DOUBLE_TAP_MS &&
    Math.hypot(e.clientX - lastTap.x, e.clientY - lastTap.y) < DOUBLE_TAP_PX
  ) {
    lastTap = null
    toggleDoubleTap(e.clientX, e.clientY)
  } else {
    lastTap = { time: now, x: e.clientX, y: e.clientY }
  }
}

function onWheel(e: WheelEvent): void {
  const dy = e.deltaMode === 1 ? e.deltaY * 16 : e.deltaMode === 2 ? e.deltaY * 400 : e.deltaY
  const sensitivity = e.ctrlKey ? 0.01 : 0.0025
  const factor = clamp(Math.exp(-dy * sensitivity), 0.5, 2)
  zoomTo(scale.value * factor, e.clientX, e.clientY, false)
}

function onLoad(): void {
  loaded.value = true
  measureNative()
  const [clampedTx, clampedTy] = clampTranslation(scale.value, tx.value, ty.value)
  tx.value = clampedTx
  ty.value = clampedTy
}

function onError(e: Event): void {
  loaded.value = false
  emit('error', e)
}

watch(
  () => props.src,
  () => {
    pointers.clear()
    dragging.value = false
    lastTap = null
    loaded.value = false
    reset(false)
    void nextTick(() => {
      const img = imgEl.value
      if (img?.complete && img.naturalWidth > 0) onLoad()
    })
  },
)

const ro = new ResizeObserver(() => {
  measureNative()
  const [clampedTx, clampedTy] = clampTranslation(scale.value, tx.value, ty.value)
  tx.value = clampedTx
  ty.value = clampedTy
})

onMounted(() => {
  if (stageEl.value) ro.observe(stageEl.value)
  const img = imgEl.value
  if (img?.complete && img.naturalWidth > 0) onLoad()
})

onBeforeUnmount(() => {
  ro.disconnect()
  pointers.clear()
})

defineExpose({
  zoomIn: () => zoomBy(STEP),
  zoomOut: () => zoomBy(1 / STEP),
  reset: () => reset(true),
})
</script>

<template>
  <div
    ref="stageEl"
    class="zoom-stage relative flex size-full select-none items-center justify-center overflow-hidden"
    :class="stageCursor"
    @pointerdown="onPointerDown"
    @pointermove="onPointerMove"
    @pointerup="onPointerUp"
    @pointercancel="onPointerUp"
    @wheel.prevent="onWheel"
    @gesturestart.prevent
    @gesturechange.prevent
  >
    <img
      ref="imgEl"
      :src="src"
      :alt="alt"
      draggable="false"
      class="zoom-img block object-contain"
      :class="[frameClass, scale <= 1.01 ? 'cursor-zoom-in' : '', imgClass, { 'is-animating': animating }]"
      :style="imgStyle"
      @load="onLoad"
      @error="onError"
    />

    <div
      v-if="loaded"
      class="zoom-controls absolute bottom-3 left-1/2 z-10 flex -translate-x-1/2 items-center gap-0.5 rounded-full px-1 py-0.5"
      :class="dark ? 'zoom-controls-dark' : 'zoom-controls-surface'"
      @pointerdown.stop
      @click.stop
    >
      <button
        type="button"
        class="zoom-btn"
        :disabled="scale <= 1.005"
        :title="t('chat.image.zoomOut')"
        :aria-label="t('chat.image.zoomOut')"
        @click="zoomBy(1 / STEP)"
      >
        <Icon name="minus" :size="14" />
      </button>
      <button
        type="button"
        class="zoom-pct font-mono text-micro tabular-nums"
        :disabled="scale <= 1.005"
        :title="t('chat.image.zoomReset')"
        :aria-label="t('chat.image.zoomReset')"
        @click="reset(true)"
      >
        {{ Math.round(scale * 100) }}%
      </button>
      <button
        type="button"
        class="zoom-btn"
        :disabled="scale >= maxScale - 0.005"
        :title="t('chat.image.zoomIn')"
        :aria-label="t('chat.image.zoomIn')"
        @click="zoomBy(STEP)"
      >
        <Icon name="plus" :size="14" />
      </button>
    </div>
  </div>
</template>

<style scoped>
.zoom-stage {
  touch-action: none;
}

.zoom-img {
  transform-origin: center center;
}

.zoom-img.is-animating {
  transition: transform 200ms cubic-bezier(0.22, 1, 0.36, 1);
}

@media (prefers-reduced-motion: reduce) {
  .zoom-img.is-animating {
    transition: none;
  }
}

.zoom-controls {
  backdrop-filter: blur(8px);
  -webkit-backdrop-filter: blur(8px);
}

.zoom-controls-surface {
  background: color-mix(in srgb, var(--surface) 88%, transparent);
  border: 1px solid var(--line);
  color: var(--ink-2);
  box-shadow: var(--shadow-soft-v);
}

.zoom-controls-dark {
  background: rgb(24 19 15 / 72%);
  border: 1px solid rgb(255 255 255 / 14%);
  color: rgb(255 255 255 / 85%);
}

.zoom-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 28px;
  height: 28px;
  border-radius: 9999px;
  transition:
    background-color 120ms ease,
    color 120ms ease;
}

.zoom-btn:disabled,
.zoom-pct:disabled {
  opacity: 0.38;
  cursor: default;
}

.zoom-controls-surface .zoom-btn:not(:disabled):hover,
.zoom-controls-surface .zoom-pct:not(:disabled):hover {
  background: var(--surface-2);
  color: var(--ink);
}

.zoom-controls-dark .zoom-btn:not(:disabled):hover,
.zoom-controls-dark .zoom-pct:not(:disabled):hover {
  background: rgb(255 255 255 / 12%);
  color: #ffffff;
}

.zoom-pct {
  min-width: 44px;
  height: 28px;
  padding: 0 6px;
  border-radius: 9999px;
  text-align: center;
  transition:
    background-color 120ms ease,
    color 120ms ease;
}
</style>
