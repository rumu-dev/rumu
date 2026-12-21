<script setup lang="ts">
// The image lightbox: one overlay mounted at the app root, opened from any
// thumbnail (`openLightbox`). Escape or a click on the scrim closes it;
// pinch, double-tap, wheel and +/-/0 zoom inside the stage. The scrim is
// deliberately darker than `--scrim`: a photograph needs the desk to step back.
import { onBeforeUnmount, onMounted, ref } from 'vue'
import { t } from '../i18n'
import { closeLightbox, state } from '../lib/store'
import Icon from './ui/Icon.vue'
import ZoomableImage from './ui/ZoomableImage.vue'

const viewer = ref<InstanceType<typeof ZoomableImage> | null>(null)

// Capture phase, before the panels and drawers below it hear the key.
function onKey(e: KeyboardEvent): void {
  if (!state.lightbox) return
  if (e.key === 'Escape') {
    e.stopPropagation()
    closeLightbox()
  } else if (e.key === '+' || e.key === '=') {
    e.stopPropagation()
    e.preventDefault()
    viewer.value?.zoomIn()
  } else if (e.key === '-') {
    e.stopPropagation()
    e.preventDefault()
    viewer.value?.zoomOut()
  } else if (e.key === '0') {
    e.stopPropagation()
    e.preventDefault()
    viewer.value?.reset()
  }
}

onMounted(() => window.addEventListener('keydown', onKey, true))
onBeforeUnmount(() => window.removeEventListener('keydown', onKey, true))
</script>

<template>
  <Teleport to="body">
    <Transition
      enter-active-class="transition-opacity duration-200"
      enter-from-class="opacity-0"
      leave-active-class="transition-opacity duration-150"
      leave-to-class="opacity-0"
    >
      <div
        v-if="state.lightbox"
        class="lightbox fixed inset-0 z-70"
        role="dialog"
        aria-modal="true"
        :aria-label="state.lightbox.name ?? t('chat.image.open')"
      >
        <ZoomableImage
          ref="viewer"
          :src="state.lightbox.src"
          :alt="state.lightbox.name ?? t('chat.image.alt')"
          dark
          backdrop-close
          frame-class="max-h-[calc(100%-7.5rem)] max-w-[calc(100%-2rem)] sm:max-h-[calc(100%-8.5rem)] sm:max-w-[calc(100%-4rem)]"
          img-class="rounded-control shadow-pop"
          @backdrop-click="closeLightbox()"
        />

        <div
          v-if="state.lightbox.name"
          class="pointer-events-none absolute top-4 right-14 left-4 z-10 flex min-w-0 items-baseline gap-2"
        >
          <span class="lightbox-title truncate text-meta">{{ state.lightbox.name }}</span>
          <span v-if="state.lightbox.width" class="lightbox-dims flex-none font-mono text-micro">
            {{ state.lightbox.width }}×{{ state.lightbox.height }}
          </span>
        </div>

        <button
          class="lightbox-close absolute top-3.5 right-3.5 z-10 flex size-9 items-center justify-center rounded-full transition-colors"
          :title="t('chat.image.close')"
          :aria-label="t('chat.image.close')"
          @click="closeLightbox()"
        >
          <Icon name="close" :size="16" />
        </button>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.lightbox {
  background: rgb(24 19 15 / 88%);
}

.lightbox-title {
  color: rgb(255 255 255 / 88%);
}

.lightbox-dims {
  color: rgb(255 255 255 / 55%);
}

.lightbox-close {
  color: rgb(255 255 255 / 82%);
}

.lightbox-close:hover {
  background: rgb(255 255 255 / 12%);
  color: #ffffff;
}
</style>
