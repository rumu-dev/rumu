<script setup lang="ts">
// The row shown where an owed reply would be: the branch's last turn failed
// and never got its answer. It comes from the branch's recorded failure while
// the reply is still owed (`owedReply`), so it survives a reload; answered
// failures and hook-refused prompts stay quiet. Short errors stay on one row
// (wrapping on narrow screens, never truncated); multi-line or long errors
// open into a selectable mono block that folds only past a few lines. Retry
// runs the turn again in place.
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { t } from '../../i18n'
import type { OwedReply } from '../../lib/store'
import { retryBranch, useBranchView } from '../../lib/store'
import { toast } from '../../lib/state/ui'
import { copyText } from '../../lib/util'
import { vEnter } from '../../lib/motion'
import Icon from '../ui/Icon.vue'

const props = defineProps<{ owed: OwedReply }>()

const view = useBranchView()
const retrying = ref(false)
const copied = ref(false)
const expanded = ref(false)
const overflowing = ref(false)
const pre = ref<HTMLPreElement | null>(null)

const LINES = 6

const message = computed(() => props.owed.message.trim())
const detailed = computed(() => message.value.includes('\n') || message.value.length > 80)

function measure(): void {
  const el = pre.value
  if (el && !expanded.value) overflowing.value = el.scrollHeight - el.clientHeight > 2
}

let observer: ResizeObserver | undefined
let copyTimer: ReturnType<typeof setTimeout> | undefined

onMounted(() => {
  observer = new ResizeObserver(measure)
  if (pre.value) {
    observer.observe(pre.value)
    void nextTick(measure)
  }
})

onBeforeUnmount(() => {
  observer?.disconnect()
  clearTimeout(copyTimer)
})

watch(pre, (el, prev) => {
  if (prev) observer?.unobserve(prev)
  if (el) {
    observer?.observe(el)
    void nextTick(measure)
  } else {
    overflowing.value = false
  }
})

watch(message, () => {
  expanded.value = false
  void nextTick(measure)
})

async function onCopy(): Promise<void> {
  if (!message.value) return
  const ok = await copyText(message.value)
  toast('info', ok ? t('chat.error.copied') : t('common.copyFailed'))
  if (!ok) return
  copied.value = true
  clearTimeout(copyTimer)
  copyTimer = setTimeout(() => (copied.value = false), 1500)
}

async function onRetry(): Promise<void> {
  if (retrying.value) return
  retrying.value = true
  try {
    await retryBranch(view.branch.value)
  } finally {
    retrying.value = false
  }
}
</script>

<template>
  <div
    v-enter="'enter-fade'"
    class="min-w-0 overflow-hidden rounded-control border border-danger/35 bg-danger-soft"
  >
    <div class="flex min-w-0 gap-2.5 px-3.5 py-2" :class="detailed ? 'items-center' : 'items-start'">
      <Icon name="error" :size="14" class="text-danger" :class="{ 'mt-0.5': !detailed }" />
      <span v-if="detailed" class="min-w-0 flex-1 text-meta font-medium text-danger">
        {{ t('chat.error.title') }}
      </span>
      <span v-else class="min-w-0 flex-1 text-meta leading-5 wrap-anywhere text-danger select-text">
        {{ message || t('chat.error.interrupted') }}
      </span>
      <div class="flex flex-none items-center gap-1.5">
        <button
          v-if="message"
          type="button"
          class="flex size-6 flex-none items-center justify-center rounded-xs text-danger/75 transition-colors hover:bg-danger/10 hover:text-danger"
          :title="copied ? t('chat.error.copied') : t('chat.error.copy')"
          :aria-label="copied ? t('chat.error.copied') : t('chat.error.copy')"
          @click="onCopy"
        >
          <Icon :name="copied ? 'ok' : 'copy'" :size="13" />
        </button>
        <button
          type="button"
          class="flex-none rounded-xs border border-danger/40 px-2.5 py-0.5 text-micro font-semibold text-danger transition-colors hover:bg-danger/10 disabled:opacity-50"
          :disabled="retrying"
          @click="onRetry"
        >
          {{ t('chat.error.retry') }}
        </button>
      </div>
    </div>

    <template v-if="detailed">
      <div class="border-t border-danger/20 px-3.5 py-2.5">
        <pre
          ref="pre"
          class="m-0 font-mono text-micro leading-[1.6] whitespace-pre-wrap wrap-anywhere text-danger/90 select-text"
          :class="expanded ? 'max-h-96 overflow-y-auto' : overflowing ? 'folded faded' : 'folded'"
          :style="!expanded ? { maxHeight: `calc(1.6em * ${LINES})` } : undefined"
          >{{ message }}</pre>
      </div>
      <button
        v-if="overflowing"
        type="button"
        class="flex w-full items-center justify-center gap-1 border-t border-danger/20 py-1.5 text-micro font-medium text-danger/80 transition-colors hover:bg-danger/10 hover:text-danger"
        :aria-expanded="expanded"
        @click="expanded = !expanded"
      >
        <Icon :name="expanded ? 'chev-up' : 'down'" :size="12" />
        {{ expanded ? t('chat.error.collapse') : t('chat.error.expand') }}
      </button>
    </template>
  </div>
</template>

<style scoped>
pre.folded {
  overflow: hidden;
}

pre.faded {
  mask-image: linear-gradient(to bottom, #000 68%, transparent);
}
</style>
