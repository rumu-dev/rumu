<script lang="ts">
import { ref, watch } from 'vue'
import { connected } from '../../lib/store'

// Grace period before showing the offline cat, counted only while the page is
// visible so returning from mobile background gives the socket time to
// reconnect without flashing grey.
const OFFLINE_DELAY = 1500
const showOffline = ref(false)
let trackerReady = false
let offlineTimer: ReturnType<typeof setTimeout> | null = null

function clearOfflineTimer(): void {
  if (offlineTimer !== null) {
    clearTimeout(offlineTimer)
    offlineTimer = null
  }
}

function syncOffline(): void {
  if (connected.value) {
    clearOfflineTimer()
    showOffline.value = false
    return
  }
  if (showOffline.value) return
  if (document.visibilityState !== 'visible') {
    clearOfflineTimer()
    return
  }
  if (offlineTimer === null) {
    offlineTimer = setTimeout(() => {
      offlineTimer = null
      if (!connected.value && document.visibilityState === 'visible') {
        showOffline.value = true
      }
    }, OFFLINE_DELAY)
  }
}

function ensureOfflineTracker(): void {
  if (trackerReady) return
  trackerReady = true
  watch(connected, syncOffline, { immediate: true })
  document.addEventListener('visibilitychange', syncOffline)
}
</script>

<script setup lang="ts">
// One live marker per turn, on the outermost disclosure (or on its own
// before there is a step to disclose). It is not an assistant settings link.
import { computed, onMounted } from 'vue'
import { catOf } from '../../lib/assistantFace'
import { state, useBranchView } from '../../lib/store'
import RumuCat from '../brand/RumuCat.vue'

defineProps<{ phase: 'waiting' | 'thinking' | 'working' }>()
const view = useBranchView()
const cat = computed(() => (state.session ? catOf(state.assistants, state.session.assistant) : undefined))
const handoff = computed(() => `${state.session?.id ?? ''}:${view.branch.value ?? view.key}`)

onMounted(ensureOfflineTracker)
</script>

<template>
  <RumuCat
    :state="showOffline ? 'offline' : phase"
    :cat="cat"
    :size="38"
    :handoff="handoff"
    class="-ml-0.5 mr-0.5 flex-none"
  />
</template>
