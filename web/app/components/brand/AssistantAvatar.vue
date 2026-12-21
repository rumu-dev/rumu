<script setup lang="ts">
// An assistant's avatar: its own cat (lib/assistantFace), solid in its tone,
// standing on its own without a container tile. Without an id (one not yet
// created) the cat is plain and at rest. `near` turns the cat to face whoever
// points at it; `greet` runs a one-shot look-around on mount.
import { computed } from 'vue'
import { assistantCat, assistantFace, attentive } from '../../lib/assistantFace'
import type { DeckCat } from '../../lib/types'
import RumuCat from './RumuCat.vue'

const props = withDefaults(
  defineProps<{ id?: string; cat?: DeckCat; size?: number; near?: boolean; greet?: boolean }>(),
  { size: 48, greet: false },
)

const face = computed(() => (props.id ? assistantFace(props.id) : {}))
const pose = computed(() => (props.near ? attentive(face.value) : face.value))
const shown = computed(() => props.cat ?? (props.id ? assistantCat({ id: props.id }) : undefined))
</script>

<template>
  <span
    class="inline-flex flex-none items-center justify-center"
    :style="{ width: `${size}px`, height: `${size}px` }"
    aria-hidden="true"
  >
    <RumuCat :size="size" :pose="pose" :cat="shown" :greet="greet && !near" />
  </span>
</template>
