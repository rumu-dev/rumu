<script setup lang="ts">
// The open session's project selector, above the composer beside the assistant
// pill (mirroring the landing page's SessionPickers): opens a menu to move the
// session to another project, leave its own, open project settings, or promote
// an unassigned session into a new project. Shows an inline undo chip when the
// session was attached automatically.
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

function settings(close: () => void): void {
  close()
  if (id.value) openPage('projects', id.value)
}

function promote(close: () => void): void {
  close()
  if (!info.value) return
  startPromoteSession(info.value.id, info.value.title, state.pathState?.ad_hoc_workspace ?? null)
}
</script>

<template>
  <span class="flex min-w-0 items-center gap-1">
    <Popover :label="t('chat.header.project')" placement="top-start">
      <template #trigger="{ open, toggle }">
        <button
          type="button"
          class="inline-flex min-w-0 items-center gap-1.5 rounded-full bg-surface-2 py-1 pr-2 pl-2.5 text-meta font-semibold text-ink-2 transition-colors hover:text-ink"
          :class="{ 'text-ink': open }"
          :title="t('chat.header.moveProject')"
          :aria-expanded="open"
          @click="toggle"
        >
          <ProjectSeal v-if="project" :project="project" :size="16" />
          <Icon v-else name="mount" :size="14" class="flex-none text-ink-3" />
          <span class="truncate">{{
            id ? (project?.name ?? id.slice(0, 8)) : t('chat.newSession.noProject')
          }}</span>
          <Icon name="down" :size="12" class="flex-none text-ink-3" />
        </button>
      </template>
      <template #default="{ close }">
        <div class="panel-head">{{ t('chat.header.project') }}</div>
        <ProjectChoices :selected="id" @pick="pick($event, close)" />
        <template v-if="id">
          <div class="my-1 border-t border-line-soft" />
          <button type="button" class="menu-item" @click="settings(close)">
            <Icon name="settings" :size="13" class="flex-none text-ink-3" />
            <span class="truncate text-secondary font-medium text-ink">{{
              t('chat.sidebar.projectSettings')
            }}</span>
          </button>
        </template>
        <template v-else-if="info">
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
    <button
      v-if="autoAttached"
      type="button"
      class="flex-none rounded-control px-1.5 py-0.5 text-micro font-semibold text-ink-3 transition-colors hover:bg-surface-2 hover:text-ink"
      :title="t('chat.header.undoAutoProjectTitle')"
      @click="undoAuto"
    >
      {{ t('chat.header.undoAutoProject') }}
    </button>
  </span>
</template>
