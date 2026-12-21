<script setup lang="ts">
// A branch's conversation with the composer at its foot: the chat's main
// line (ChatView), or a sub-agent beside it (AgentPanel provides its view).
// The slot replaces the conversation — the chat puts its other views there —
// and gets the composer, where the rail stops. The side questions card
// floats over the conversation (not over the chat's other views).
import { computed, ref } from 'vue'
import { t } from '../../i18n'
import { connected, moveToBackground, state, useBranchView } from '../../lib/store'
import { openPage } from '../../lib/router'
import { assistantCat } from '../../lib/assistantFace'
import type { CatState } from '../../lib/cat'
import RumuCat from '../brand/RumuCat.vue'
import Composer from './Composer.vue'
import ConversationView from './ConversationView.vue'
import SelectionBar from './SelectionBar.vue'
import SessionProject from './SessionProject.vue'
import SidePop from './SidePop.vue'
import TasksPanel from './TasksPanel.vue'
import PluginStatus from '../plugins/PluginStatus.vue'
import Icon from '../ui/Icon.vue'

const view = useBranchView()
const queued = view.queued

const rootEl = ref<HTMLElement | null>(null)
const rootOf = (): HTMLElement | null => rootEl.value

const composerEl = ref<HTMLElement | null>(null)
/** The composer takes queued prompts back (their keys sit above it). */
const composer = ref<InstanceType<typeof Composer> | null>(null)

/** The view reads the composer through a getter: a template ref passed
 *  straight through a prop trips vue-tsc's HTMLElement unwrap, hence the
 *  cast. */
function composerRoot(): HTMLElement | null {
  return composerEl.value as unknown as HTMLElement | null
}

/** The open session's assistant, shown beside the project pill above the
 *  composer so both session scope controls stay paired as on the landing page. */
const scope = computed(() => {
  const s = state.session
  if (!s || view.sub || view.side) return null
  const assistant = state.assistants.find((a) => a.id === s.assistant)
  return {
    assistant: s.assistant,
    assistantName: assistant?.name ?? s.assistant.slice(0, 8),
    cat: assistantCat(assistant ?? { id: s.assistant }),
  }
})

const catState = computed<CatState>(() => {
  if (!connected.value) return 'offline'
  if (view.busy.value) {
    const d = view.delta.value
    return d?.text || d?.calls.length ? 'working' : d?.reasoning ? 'thinking' : 'waiting'
  }
  return 'idle'
})

const catPose = computed(() =>
  connected.value && !view.busy.value && view.owed.value ? { squint: 1, grey: 0.5 } : undefined,
)
</script>

<template>
  <div ref="rootEl" class="relative flex min-h-0 flex-1 flex-col">
    <slot :composer-of="composerRoot">
      <ConversationView :composer-of="composerRoot" />
    </slot>
    <SidePop v-if="!view.side && (view.sub || state.view === 'chat')" :root="rootOf" />

    <!-- min-h-0: a tall decision panel shrinks into the room left above the
         sheet's foot instead of pushing the send row past its edge -->
    <!-- in a side question's card the sheet sits close to the card's edges -->
    <div
      ref="composerEl"
      class="relative flex min-h-0 flex-col"
      :class="view.side ? 'px-2 pt-1 pb-2' : 'px-3 pt-1 pb-3 sm:px-6 sm:pb-5'"
    >
      <!-- a selection's keys float over the conversation's foot -->
      <div
        class="pointer-events-none absolute inset-x-3 bottom-full z-10 flex justify-center pb-1 sm:inset-x-6 [&>*]:pointer-events-auto"
      >
        <SelectionBar />
      </div>
      <!-- steering prompts accepted while busy, until they are written; "send
           now" moves the running commands to the background so they land at
           once -->
      <div v-if="queued.length" class="mx-auto mb-1.5 flex w-full max-w-[var(--col-max)] flex-col gap-1">
        <div
          v-for="q in queued"
          :key="q.id"
          class="ml-auto flex w-fit max-w-[85%] items-start gap-1 rounded-sheet rounded-br-xs border border-dashed border-brand/40 bg-brand-soft/50 py-2 pr-2 pl-4 text-message text-ink-3 sm:max-w-[70%]"
        >
          <span class="min-w-0 flex-1"
            ><span class="mr-1.5 text-micro font-semibold text-ink-2">{{ t('chat.header.queued') }}</span
            >{{ q.text }}</span
          >
          <button
            v-if="view.busy.value"
            class="icon-btn size-6 flex-none"
            :title="t('chat.header.sendNowTitle')"
            :aria-label="t('chat.header.sendNow')"
            @click="moveToBackground(view.branch.value)"
          >
            <Icon name="send" :size="13" />
          </button>
          <button
            class="icon-btn size-6 flex-none"
            :title="t('chat.header.takeBack')"
            :aria-label="t('chat.header.takeBack')"
            @click="composer?.takeBack(q.id)"
          >
            <Icon name="close" :size="13" />
          </button>
        </div>
      </div>
      <!-- the plugins' status items, about the session shown -->
      <PluginStatus v-if="!view.sub" />
      <!-- the open session's assistant (live mascot) and project selector -->
      <div
        v-if="scope"
        class="mx-auto mb-1.5 flex w-full max-w-[var(--col-max)] min-w-0 items-center gap-1.5 px-1.5"
      >
        <button
          type="button"
          class="inline-flex min-w-0 items-center gap-1.5 rounded-full bg-surface-2 py-1 pr-2.5 pl-2 text-meta font-semibold text-ink-2 transition-colors hover:text-ink"
          :title="scope.assistantName"
          @click="openPage('assistants', scope.assistant)"
        >
          <RumuCat :state="catState" :pose="catPose" :cat="scope.cat" :size="18" class="flex-none" />
          <span class="truncate">{{ scope.assistantName }}</span>
        </button>
        <SessionProject />
      </div>
      <!-- background tasks of this branch: a tab on the composer's edge -->
      <TasksPanel />
      <Composer ref="composer" />
    </div>
  </div>
</template>
