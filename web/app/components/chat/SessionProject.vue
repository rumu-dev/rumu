<script setup lang="ts">
// The open session's project, beside its view tabs: its chip (seal and
// name; it opens the project's page) when it is in one, an inline undo button
// when the session was attached automatically, and a menu that moves it to
// another project, leaves its own, or promotes an unassigned session into a
// new project.
import { computed } from 'vue'
import { t } from '../../i18n'
import { moveSession, startPromoteSession, state } from '../../lib/store'
import { openPage } from '../../lib/router'
import ProjectSeal from '../brand/ProjectSeal.vue'
import Icon from '../ui/Icon.vue'
import Popover from '../ui/Popover.vue'
import ProjectChoices from './ProjectChoices.vue'

/** The session as the list has it: a move shows before its push. */
const info = computed(() => state.sessions.find((s) => s.id === state.sessionId) ?? state.session)
const id = computed(() => info.value?.project ?? null)
const project = computed(() => state.projects.find((p) => p.id === id.value) ?? null)
const autoAttached = computed(
  () => !!id.value && !!state.pathState?.mounts.some((m) => m.project && m.auto && m.deck === id.value),
)

function pick(to: string | null, close: () => void): void {
  close()
  if (info.value && to !== id.value) void moveSession(info.value.id, to)
}

function undoAuto(): void {
  if (info.value) void moveSession(info.value.id, null, true)
}

function promote(close: () => void): void {
  close()
  if (!info.value) return
  startPromoteSession(info.value.id, info.value.title, state.pathState?.ad_hoc_workspace ?? null)
}
</script>

<template>
  <span class="flex min-w-0 items-center gap-1">
    <button
      v-if="id"
      type="button"
      class="scope-tag"
      :title="t('chat.sidebar.projectSettings')"
      @click="openPage('projects', id)"
    >
      <ProjectSeal v-if="project" :project="project" :size="14" />
      <Icon v-else name="mount" :size="13" class="flex-none text-tool" />
      <span class="truncate">{{ project?.name ?? id.slice(0, 8) }}</span>
    </button>
    <button
      v-if="autoAttached"
      type="button"
      class="flex-none rounded-control px-1.5 py-0.5 text-micro font-semibold text-ink-3 transition-colors hover:bg-surface-2 hover:text-ink"
      :title="t('chat.header.undoAutoProjectTitle')"
      @click="undoAuto"
    >
      {{ t('chat.header.undoAutoProject') }}
    </button>
    <Popover :label="t('chat.header.project')" placement="bottom-end">
      <template #trigger="{ open, toggle }">
        <button
          type="button"
          class="icon-btn size-6 flex-none"
          :class="{ 'bg-surface-2 text-ink': open }"
          :title="t('chat.header.moveProject')"
          :aria-label="t('chat.header.moveProject')"
          :aria-expanded="open"
          @click="toggle"
        >
          <Icon :name="id ? 'edit' : 'plus'" :size="13" />
        </button>
      </template>
      <template #default="{ close }">
        <div class="panel-head">{{ t('chat.header.project') }}</div>
        <ProjectChoices :selected="id" @pick="pick($event, close)" />
        <template v-if="!id && info">
          <div class="my-1 border-t border-line-soft" />
          <button type="button" class="menu-item" @click="promote(close)">
            <Icon name="plus" :size="13" class="flex-none text-brand" />
            <span class="truncate text-secondary font-medium text-ink">{{
              t('chat.header.promoteToProject')
            }}</span>
          </button>
        </template>
      </template>
    </Popover>
  </span>
</template>
