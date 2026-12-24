<script setup lang="ts">
// A click-open popover: a trigger (slot `trigger`, given `open` + `toggle`)
// and a paper panel floated beside it (default slot, given `close`).
// Placement is @floating-ui/vue (fixed strategy, flip + shift, its height
// held to the room on its side), teleported to
// <body> so no scroller or `overflow: hidden` sheet can clip it. It is placed
// in the microtasks of the opening task, before the first paint, so it never
// shows at 0,0. A pointer down outside
// both, or Escape, closes it. Once placed, an `[autofocus]` inside takes focus
// — but for touch, where focus raises a keyboard over the panel. The trigger's
// box may shrink, so a chip in a tight row truncates instead of overflowing.
import { onBeforeUnmount, ref, watch } from 'vue'
import type { Ref } from 'vue'
import { autoUpdate, flip, offset, shift, size, useFloating } from '@floating-ui/vue'
import type { Placement } from '@floating-ui/vue'

const props = withDefaults(
  defineProps<{
    placement?: Placement
    label: string
    wide?: boolean
    /** A compact action menu (tight padding, narrow panel). */
    menu?: boolean
    /** The trigger fills its row, as a form field does. */
    block?: boolean
    /** The panel's ARIA role; `menu` for an action menu. */
    role?: 'dialog' | 'menu'
    /** Teleport target; position absolutely inside it. A modal `<dialog>`
     *  makes everything outside inert, so pass the dialog itself. */
    to?: string
    /** Flex-column layout that clips overflow so inner content (fixed header/footer
     *  around a scrollable list) manages its own scroll. */
    column?: boolean
  }>(),
  {
    placement: 'bottom-end',
    wide: false,
    menu: false,
    block: false,
    role: 'dialog',
    column: false,
  },
)

const open = ref(false)
const anchor = ref<HTMLElement | null>(null)
const panel = ref<HTMLElement | null>(null)
/** Told when it opens or closes: a host with its own Escape (a pending
 *  decision declines on it) leaves that key to the open popover. */
const emit = defineEmits<{ 'update:open': [open: boolean]; escape: [] }>()

function show(): void {
  open.value = true
}
function toggle(): void {
  open.value = !open.value
}
function close(): void {
  open.value = false
}

defineExpose({ open: show, close, toggle, isOpen: open })

const { floatingStyles, isPositioned } = useFloating(
  // Template refs are narrowed by vue-tsc; floating-ui just reads them.
  anchor as unknown as Readonly<Ref<HTMLElement | null>>,
  panel as unknown as Readonly<Ref<HTMLElement | null>>,
  {
    open,
    placement: props.placement,
    // A contained panel is absolute to its target; the default escapes
    // scrollers and sheets as a viewport-fixed layer.
    strategy: props.to ? 'absolute' : 'fixed',
    // left/top rather than a transform: the entrance below animates
    // `translate`, and must never carry the panel in from the corner.
    transform: false,
    whileElementsMounted: autoUpdate,
    middleware: [
      offset(8),
      flip({ padding: 8 }),
      shift({ padding: 8 }),
      size({
        padding: 8,
        apply({ availableHeight, elements }) {
          elements.floating.style.maxHeight = `${Math.min(availableHeight, 560)}px`
        },
      }),
    ],
  },
)

function onPointer(e: PointerEvent): void {
  const target = e.target as Node
  if (!anchor.value?.contains(target) && !panel.value?.contains(target)) close()
}
function onKey(e: KeyboardEvent): void {
  if (e.key !== 'Escape' || e.isComposing) return
  // Close only the popover: a dialog behind it stays open.
  e.preventDefault()
  e.stopPropagation()
  close()
  // Put focus back on the trigger that opened the panel.
  anchor.value?.querySelector<HTMLElement>('button, [href], [tabindex]')?.focus()
  emit('escape')
}

watch(open, (v) => {
  emit('update:open', v)
  if (v) {
    document.addEventListener('pointerdown', onPointer, true)
    window.addEventListener('keydown', onKey, true)
  } else {
    document.removeEventListener('pointerdown', onPointer, true)
    window.removeEventListener('keydown', onKey, true)
  }
})

// Focus once placed: before that the panel sits at 0,0.
watch(
  isPositioned,
  (v) => {
    if (v && !matchMedia('(pointer: coarse)').matches) {
      const el = panel.value?.querySelector<HTMLElement>('[autofocus]')
      el?.focus({ preventScroll: true })
      if (el instanceof HTMLInputElement && el.value) el.setSelectionRange(el.value.length, el.value.length)
    }
  },
  { flush: 'post' },
)

onBeforeUnmount(close)
</script>

<template>
  <div ref="anchor" class="min-w-0" :class="block ? 'flex w-full' : 'inline-flex'">
    <slot name="trigger" :open="open" :toggle="toggle" />
  </div>
  <Teleport :to="to || 'body'">
    <Transition
      enter-active-class="transition-[opacity,translate] duration-150 ease-soft"
      enter-from-class="-translate-y-1 opacity-0"
      leave-active-class="transition-opacity duration-100"
      leave-to-class="opacity-0"
    >
      <div
        v-if="open"
        ref="panel"
        data-popover
        :role="role"
        :aria-label="label"
        :style="floatingStyles"
        class="z-60 rounded-card border border-line-soft bg-surface shadow-pop"
        :class="[
          column ? 'flex flex-col overflow-hidden' : 'overflow-y-auto',
          menu
            ? 'w-[min(220px,calc(100vw-1rem))] p-1'
            : wide
              ? 'w-[min(440px,calc(100vw-1rem))] p-3'
              : 'w-[min(360px,calc(100vw-1rem))] p-3',
        ]"
      >
        <slot :close="close" :positioned="isPositioned" />
      </div>
    </Transition>
  </Teleport>
</template>
