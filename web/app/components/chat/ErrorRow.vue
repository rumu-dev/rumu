<script setup lang="ts">
// The row shown where an owed reply would be: the branch's last turn failed
// and never got its answer. It comes from the branch's recorded failure while
// the reply is still owed (`owedReply`), so it survives a reload; answered
// failures and hook-refused prompts stay quiet. Retry runs the turn again in
// place.
import { ref } from 'vue'
import { t } from '../../i18n'
import type { OwedReply } from '../../lib/store'
import { retryBranch, useBranchView } from '../../lib/store'
import { vEnter } from '../../lib/motion'

defineProps<{ owed: OwedReply }>()

const view = useBranchView()
const retrying = ref(false)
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
    class="flex min-w-0 items-center gap-2.5 rounded-control border border-danger/35 bg-danger-soft py-1.5 pr-1.5 pl-3"
  >
    <span class="min-w-0 flex-1 truncate text-meta text-danger" :title="owed.message || undefined">
      {{ owed.message || t('chat.error.interrupted') }}
    </span>
    <button
      class="flex-none rounded-xs border border-danger/40 px-2 py-0.5 text-micro font-semibold text-danger transition-colors hover:bg-danger/10 disabled:opacity-50"
      :disabled="retrying"
      @click="onRetry"
    >
      {{ t('chat.error.retry') }}
    </button>
  </div>
</template>
