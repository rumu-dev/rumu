<script setup lang="ts">
// A titled group of SettingRows: the title above a bordered box, hairlines
// between the rows inside it. `#after` goes under the box (a preview).
defineProps<{ title?: string }>()
</script>

<template>
  <section class="flex flex-col">
    <h3 v-if="title" class="field-label mb-2 px-1">{{ title }}</h3>
    <div class="flex flex-col divide-y divide-line-soft rounded-card border border-line px-4"><slot /></div>
    <slot name="after" />
  </section>
</template>
