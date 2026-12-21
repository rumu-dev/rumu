<script setup lang="ts">
// One live marker per turn, on the outermost disclosure (or on its own
// before there is a step to disclose). It is not an assistant settings link.
import { computed } from 'vue'
import { catOf } from '../../lib/assistantFace'
import { connected, state, useBranchView } from '../../lib/store'
import RumuCat from '../brand/RumuCat.vue'

defineProps<{ phase: 'waiting' | 'thinking' | 'working' }>()
const view = useBranchView()
const cat = computed(() => (state.session ? catOf(state.assistants, state.session.assistant) : undefined))
const handoff = computed(() => `${state.session?.id ?? ''}:${view.branch.value ?? view.key}`)
</script>

<template>
  <RumuCat
    :state="connected ? phase : 'offline'"
    :cat="cat"
    :size="38"
    :handoff="handoff"
    class="-ml-0.5 mr-0.5 flex-none"
  />
</template>
