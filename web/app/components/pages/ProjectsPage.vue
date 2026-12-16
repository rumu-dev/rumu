<script setup lang="ts">
// The projects page: the projects as a grid of cards. A project opens at
// `/projects/<id>`, `?new` is its creation form. At the desktop breakpoint it
// is a dialog over the grid; narrower, it takes the sheet's whole width with
// the header as the trail back.
import { computed, watch } from 'vue'
import { t } from '../../i18n'
import { layout, leaveItem } from '../../lib/layout'
import { SWAP } from '../../lib/motion'
import { openPage } from '../../lib/router'
import { clearPendingPromote, connected, refreshProjects, state } from '../../lib/store'
import Icon from '../ui/Icon.vue'
import Modal from '../ui/Modal.vue'
import PageSheet from './PageSheet.vue'
import ProjectCard from './ProjectCard.vue'
import ProjectForm from './ProjectForm.vue'

const route = computed(() => state.page!)

/** The open item's crumb, or none on the grid (or for a stale item). */
const crumb = computed(() => {
  const r = route.value
  if (r.fresh) return t('projects.add')
  return state.projects.find((p) => p.id === r.item)?.name ?? null
})
/** The open item is a dialog over the grid rather than the sheet's body. */
const dialog = computed(() => layout.wide && !!crumb.value)
/** The item takes the sheet's body. */
const inSheet = computed(() => !layout.wide && !!crumb.value)

function leave(): void {
  clearPendingPromote()
  leaveItem()
}

// A page booted from its address mounts before the socket is up.
watch(connected, (up) => up && void refreshProjects(), { immediate: true })
</script>

<template>
  <PageSheet :title="t('projects.title')" icon="mount" tone="text-tool">
    <template #title>
      <template v-if="inSheet">
        <button type="button" class="flex-none text-ink-3 transition-colors hover:text-ink" @click="leave">
          {{ t('projects.title') }}
        </button>
        <Icon name="chevron" :size="14" class="-mx-1 flex-none text-ink-3" />
        <span class="min-w-0 truncate">{{ crumb }}</span>
      </template>
      <span v-else class="truncate">{{ t('projects.title') }}</span>
    </template>

    <Transition v-bind="SWAP" mode="out-in">
      <div v-if="inSheet" :key="`${route.page}/${route.item}`" class="flex min-h-0 flex-1 flex-col">
        <ProjectForm />
      </div>

      <div v-else class="min-h-0 flex-1 overflow-y-auto px-4 pt-5 pb-8 sm:px-6">
        <div class="stagger grid grid-cols-[repeat(auto-fill,minmax(14rem,1fr))] gap-4">
          <ProjectCard
            v-for="(p, i) in state.projects"
            :key="p.id"
            :project="p"
            :style="{ '--i': i }"
            @open="openPage('projects', p.id)"
          />
          <button
            type="button"
            :style="{ '--i': state.projects.length }"
            class="flex min-h-36 items-center justify-center gap-2 rounded-card border border-dashed border-line text-secondary text-ink-3 transition-colors duration-200 hover:border-ink-3 hover:bg-surface-2/40 hover:text-ink"
            @click="openPage('projects', null, true)"
          >
            <Icon name="plus" :size="15" />
            {{ t('projects.add') }}
          </button>
        </div>
      </div>
    </Transition>

    <Modal
      :open="dialog"
      :label="crumb ?? ''"
      :z="55"
      wrapper-class="p-8"
      @close="leave"
      panel-class="max-h-full w-[min(36rem,100%)] rounded-sheet"
    >
      <PageSheet modal :title="crumb ?? ''" @close="leave">
        <template #title>
          <span class="truncate">{{ crumb }}</span>
        </template>
        <Transition v-bind="SWAP" mode="out-in">
          <div :key="`${route.page}/${route.item}`" class="flex min-h-0 flex-1 flex-col">
            <ProjectForm />
          </div>
        </Transition>
      </PageSheet>
    </Modal>
  </PageSheet>
</template>
