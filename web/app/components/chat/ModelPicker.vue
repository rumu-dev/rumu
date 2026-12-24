<script setup lang="ts">
// The composer's model chip: the model the next prompt on the shown branch
// runs on and its reasoning effort, picked from the ModelMenu. Its first row
// follows the assistant's model; the effort bar at the foot sets the effort on
// the shown model, which pins that model.
//
// Keyboard: Alt+M toggles the picker (or `/model` in the composer), Alt+E
// cycles reasoning effort directly, ←/→ inside the open picker (when the search
// input is empty) step effort, and picking or pressing Esc returns focus to
// the composer.
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { t } from '../../i18n'
import { openPage } from '../../lib/router'
import { assistantModel, models, resolvePick } from '../../lib/state/models'
import { useBranchView } from '../../lib/state/branchView'
import type { Effort } from '../../lib/generated/Effort'
import type { ModelInfo } from '../../lib/generated/ModelInfo'
import Icon from '../ui/Icon.vue'
import Popover from '../ui/Popover.vue'
import ModelMenu from './ModelMenu.vue'

const emit = defineEmits<{ 'focus-composer': [] }>()

const view = useBranchView()
const use = computed(() => view.model.value)
const pick = view.pick
const resolved = computed(() => resolvePick(use.value))
const settings = computed(() => models.settings)
const empty = computed(() => !settings.value?.aliases.length && !settings.value?.providers.length)
const own = computed(() => assistantModel())
const ownLabel = computed(() => {
  const m = own.value
  if (!m) return ''
  const r = resolvePick(m)
  return [m.model, r?.effort].filter(Boolean).join(' · ')
})
const lead = computed(() =>
  own.value ? { label: t('settings.assistantModel'), detail: ownLabel.value } : null,
)
const efforts = computed<Effort[]>(() => resolved.value?.model?.efforts ?? [])

const popover = ref<InstanceType<typeof Popover> | null>(null)
const triggerEl = ref<HTMLButtonElement | null>(null)
const seedQuery = ref('')

const isMac = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform)
const modelKey = isMac ? '⌥M' : 'Alt+M'
const effortKey = isMac ? '⌥E' : 'Alt+E'
const chipTitle = computed(() => [resolved.value?.modelRef, modelKey].filter(Boolean).join(' · '))

function open(query = ''): void {
  seedQuery.value = query
  popover.value?.open()
}

function onOpenChange(v: boolean): void {
  if (!v) seedQuery.value = ''
}

function choose(m: ModelInfo, close: () => void): void {
  if (m.ref !== use.value?.model) {
    // Moving to an alias takes its effort; another keeps the shown one.
    const effort = m.target ? undefined : (resolved.value?.effort ?? undefined)
    pick(effort ? { model: m.ref, effort } : { model: m.ref })
  }
  close()
  emit('focus-composer')
}

function follow(close: () => void): void {
  pick(null)
  close()
  emit('focus-composer')
}

function setEffort(e: Effort): void {
  const ref = resolved.value?.modelRef
  if (ref) pick({ model: ref, effort: e })
}

function stepEffort(delta: -1 | 1, wrap = false): void {
  const list = efforts.value
  if (list.length < 2) return
  const cur = resolved.value?.effort ? list.indexOf(resolved.value.effort) : -1
  const next = wrap
    ? (cur + delta + list.length) % list.length
    : Math.max(0, Math.min(list.length - 1, (cur < 0 ? 0 : cur) + delta))
  const e = list[next]
  if (e && e !== resolved.value?.effort) setEffort(e)
}

function configure(close: () => void): void {
  close()
  openPage('settings', 'providers')
}

function onGlobalKey(e: KeyboardEvent): void {
  if (e.defaultPrevented || e.isComposing || !e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return
  if (e.code !== 'KeyM' && e.code !== 'KeyE') return
  if (popover.value?.isOpen) {
    e.preventDefault()
    if (e.code === 'KeyM') {
      popover.value.close()
      emit('focus-composer')
    } else {
      stepEffort(1, true)
    }
    return
  }
  if (document.querySelector('[aria-modal="true"], dialog[open], [data-popover]')) return
  if (!triggerEl.value?.checkVisibility()) return
  if (!view.holds(document.activeElement ?? document.body)) return
  if (e.code === 'KeyM') {
    e.preventDefault()
    open()
  } else if (efforts.value.length > 1) {
    e.preventDefault()
    stepEffort(1, true)
  }
}

onMounted(() => window.addEventListener('keydown', onGlobalKey))
onBeforeUnmount(() => window.removeEventListener('keydown', onGlobalKey))

defineExpose({ open })
</script>

<template>
  <Popover
    v-if="settings"
    ref="popover"
    :label="t('settings.modelPicker')"
    placement="top-start"
    wide
    column
    @escape="emit('focus-composer')"
    @update:open="onOpenChange"
  >
    <template #trigger="{ open: isOpen, toggle }">
      <button
        ref="triggerEl"
        type="button"
        class="inline-flex min-w-0 items-center gap-1.5 rounded-full py-1 pr-2 pl-2.5 text-meta font-semibold text-ink-2 transition-colors hover:bg-surface-2 hover:text-ink"
        :class="{ 'bg-surface-2 text-ink': isOpen }"
        :title="chipTitle"
        :aria-expanded="isOpen"
        @click="toggle"
      >
        <Icon name="model" :size="14" class="flex-none text-ink-3" />
        <span class="truncate">{{ resolved?.label }}</span>
        <span v-if="efforts.length > 1" class="flex-none text-ink-3">· {{ resolved?.effort }}</span>
        <Icon name="down" :size="12" class="flex-none text-ink-3" />
      </button>
    </template>
    <template #default="{ close, positioned }">
      <ModelMenu
        :selected="use?.model ?? null"
        :lead="lead"
        :initial-query="seedQuery"
        :positioned="positioned"
        @pick="choose($event, close)"
        @pick-lead="follow(close)"
        @step="stepEffort($event)"
        @add="close"
      >
        <template v-if="!empty" #foot>
          <button
            type="button"
            class="mt-1 flex items-center gap-2 rounded-control px-2.5 py-1.5 text-left text-meta text-ink-3 transition-colors hover:bg-surface-2 hover:text-ink"
            @click="configure(close)"
          >
            <Icon name="settings" :size="13" />
            {{ t('settings.editModels') }}
          </button>
        </template>
      </ModelMenu>
      <div
        v-if="efforts.length > 1"
        class="-mx-3 mt-2 -mb-3 flex flex-none flex-wrap items-center gap-x-2.5 gap-y-1.5 border-t border-line-soft bg-surface px-3 pt-2 pb-3"
      >
        <span class="flex flex-none items-center gap-1 text-meta font-semibold text-ink-3" :title="effortKey">
          <Icon name="brain" :size="13" />
          {{ t('settings.effort') }}
        </span>
        <div
          class="flex flex-1 rounded-control bg-surface-2 p-0.5"
          role="radiogroup"
          :aria-label="t('settings.effort')"
        >
          <button
            v-for="e in efforts"
            :key="e"
            type="button"
            role="radio"
            :aria-checked="resolved?.effort === e"
            class="flex-1 rounded-xs px-1.5 py-0.5 text-meta font-semibold transition-colors duration-150"
            :class="resolved?.effort === e ? 'bg-surface text-ink shadow-soft' : 'text-ink-3 hover:text-ink'"
            @mousedown.prevent
            @click="setEffort(e)"
          >
            {{ e }}
          </button>
        </div>
      </div>
    </template>
  </Popover>
</template>
