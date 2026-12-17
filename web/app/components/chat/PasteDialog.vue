<script setup lang="ts">
// A long paste the composer took in as a file, opened to read: the text as
// it went in, and a way to put it back into the writing instead.
import { onBeforeUnmount, onMounted } from 'vue'
import { t } from '../../i18n'
import { fmtBytes } from '../../lib/util'
import Icon from '../ui/Icon.vue'
import Modal from '../ui/Modal.vue'

defineProps<{ name: string; text: string; size: number }>()
const emit = defineEmits<{ close: []; unfold: [] }>()

// Escape closes the dialog, not the panels around it.
function onKey(e: KeyboardEvent): void {
  if (e.key !== 'Escape') return
  e.stopPropagation()
  emit('close')
}
onMounted(() => window.addEventListener('keydown', onKey, true))
onBeforeUnmount(() => window.removeEventListener('keydown', onKey, true))
</script>

<template>
  <Modal
    :open="true"
    :label="name"
    :z="60"
    wrapper-class="p-3 sm:p-6"
    panel-class="w-full max-w-[720px] max-h-[80vh] rounded-sheet"
    @close="emit('close')"
  >
    <div class="flex min-h-0 flex-col gap-3 p-5">
      <header class="flex items-center gap-2">
        <Icon name="document" :size="14" class="flex-none text-ink-3" />
        <h3 class="min-w-0 truncate text-title font-bold">{{ name }}</h3>
        <span class="flex-none font-mono text-micro text-ink-3">{{ fmtBytes(size) }}</span>
        <button
          type="button"
          class="icon-btn ml-auto size-7 flex-none"
          :title="t('common.close')"
          :aria-label="t('common.close')"
          @click="emit('close')"
        >
          <Icon name="close" :size="13" />
        </button>
      </header>
      <pre
        class="min-h-0 overflow-auto rounded-control bg-surface-2 px-3 py-2 font-mono text-meta break-words whitespace-pre-wrap text-ink-2"
        >{{ text }}</pre>
      <footer class="flex items-center justify-end gap-2 pt-1">
        <button type="button" class="btn" @click="emit('close')">{{ t('common.close') }}</button>
        <button type="button" class="btn btn-primary" @click="emit('unfold')">
          {{ t('chat.composer.unfoldPaste') }}
        </button>
      </footer>
    </div>
  </Modal>
</template>
