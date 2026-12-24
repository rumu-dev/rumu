<script setup lang="ts">
// The models to pick from, as the composer's chip lists them: a fixed search
// box over a scrollable list holding the optional `lead` row (unless searching),
// the aliases (unless left out), pinned ones, then each provider's models
// (folded, but for the selected model's provider). A search shows its best
// matches, in the same groups. Pins toggle in place.
//
// Keyboard navigation lives on the search input: ↑/↓ move the highlight across
// visible items (and collapsible provider headers when not searching), Enter
// picks or toggles a group, and ←/→ on an empty query step the host's effort.
// Once the hosting popover is positioned and sized, the selected row scrolls
// to the middle of the list.
import { computed, nextTick, ref, watch } from 'vue'
import { t } from '../../i18n'
import { editSettings, models } from '../../lib/state/models'
import type { ModelInfo } from '../../lib/generated/ModelInfo'
import { debounced, fuzzyFind } from '../../lib/util'
import Icon from '../ui/Icon.vue'
import NoProviders from '../settings/NoProviders.vue'

export interface LeadOption {
  label: string
  detail?: string
}

const props = withDefaults(
  defineProps<{
    selected: string | null
    aliases?: boolean
    /** Optional top row (e.g. "Follow assistant model" or clearable placeholder),
     *  shown when not searching and selected when `selected === null`. */
    lead?: LeadOption | null
    /** Initial search text (e.g. from `/model opus`). */
    initialQuery?: string
    /** Set once the hosting popover has been positioned and constrained in height. */
    positioned?: boolean
  }>(),
  { aliases: true, lead: null, initialQuery: '', positioned: true },
)
const emit = defineEmits<{
  pick: [model: ModelInfo]
  pickLead: []
  add: []
  /** Left/Right arrow pressed while the search input is empty. */
  step: [delta: -1 | 1]
}>()

const query = ref(props.initialQuery)
const settings = computed(() => models.settings)

const [q, flushQuery] = debounced(() => query.value.trim())

/** Matches shown at first, and how many more each "show more" adds. */
const SHOWN = 50
const STEP = 100
const shown = ref(SHOWN)

const aliases = computed(() =>
  props.aliases
    ? fuzzyFind(q.value, settings.value?.aliases ?? [], [(m) => m.name, (m) => m.target?.model])
    : [],
)

/** Nothing to pick from yet: only the way to add a provider. */
const empty = computed(
  () => !settings.value?.providers.length && !(props.aliases && settings.value?.aliases.length),
)

type Group = { key: string; name: string; models: ModelInfo[] }

/** Pinned models first, then each provider's unpinned ones; searched, the
 *  best [`shown`] matches by name, id, ref or provider's name, the
 *  providers in the order of their best, and how many more there are. */
const groups = computed(() => {
  let found = (settings.value?.providers ?? []).flatMap((p) => p.models.map((m) => ({ m, p })))
  let more = 0
  if (q.value) {
    found = fuzzyFind(
      q.value,
      found,
      [(x) => x.m.name, (x) => x.m.id, (x) => x.m.ref, (x) => x.p.name],
      [1, 1, 0.8, 0.8],
    )
    more = Math.max(0, found.length - shown.value)
    found = found.slice(0, shown.value)
  }
  const list: Group[] = []
  const pinned = found.filter((x) => x.m.pinned).map((x) => x.m)
  if (pinned.length) list.push({ key: 'pinned', name: t('settings.pinned'), models: pinned })
  const byProvider = new Map<string, Group>()
  for (const { m, p } of found) {
    if (m.pinned) continue
    let g = byProvider.get(p.id)
    if (!g) {
      g = { key: p.id, name: p.name, models: [] }
      byProvider.set(p.id, g)
      list.push(g)
    }
    g.models.push(m)
  }
  return { list, more }
})

/** Folds the user flipped, by provider id; unflipped, a provider is open
 *  iff it holds the selected model. A search opens every match. */
const folds = ref<Record<string, boolean>>({})
function isOpen(g: Group): boolean {
  if (q.value || g.key === 'pinned') return true
  return folds.value[g.key] ?? g.models.some((m) => m.ref === props.selected)
}
function toggleGroup(g: Group): void {
  folds.value = { ...folds.value, [g.key]: !isOpen(g) }
}

/** The id beside a model's name, so like-named models tell apart: the
 *  full ref among the pinned (no provider heads them), none when the name
 *  is the id. */
function idOf(m: ModelInfo, pinned: boolean): string {
  const id = pinned ? m.ref : m.id
  return id === m.name ? '' : id
}

async function togglePin(m: ModelInfo): Promise<void> {
  await editSettings('settings.pin', { model: m.ref, pinned: !m.pinned })
}

// ---- keyboard navigation & scroll-to-selected ----

type NavRow =
  | { kind: 'lead'; key: 'lead'; selected: boolean }
  | { kind: 'model'; key: string; model: ModelInfo; selected: boolean }
  | { kind: 'group'; key: string; group: Group; selected: false }

const rows = computed<NavRow[]>(() => {
  const out: NavRow[] = []
  if (!q.value && !empty.value && props.lead) {
    out.push({ kind: 'lead', key: 'lead', selected: props.selected === null })
  }
  for (const m of aliases.value) {
    out.push({ kind: 'model', key: `alias:${m.ref}`, model: m, selected: props.selected === m.ref })
  }
  for (const group of groups.value.list) {
    if (group.key !== 'pinned' && !q.value) {
      out.push({ kind: 'group', key: `group:${group.key}`, group, selected: false })
    }
    if (isOpen(group)) {
      for (const m of group.models) {
        out.push({
          kind: 'model',
          key: `${group.key}:${m.ref}`,
          model: m,
          selected: props.selected === m.ref,
        })
      }
    }
  }
  return out
})

const rowIndex = computed(() => new Map(rows.value.map((r, i) => [r.key, i])))

function selectedIndex(): number {
  if (q.value) return 0
  const i = rows.value.findIndex((r) => r.selected)
  return i >= 0 ? i : 0
}

const active = ref(selectedIndex())
const listEl = ref<HTMLElement | null>(null)

function isActive(key: string): boolean {
  return rowIndex.value.get(key) === active.value
}

function hover(key: string): void {
  const i = rowIndex.value.get(key)
  if (i !== undefined && i !== active.value) active.value = i
}

/** Scroll only the list container (never outer ancestors) to keep the active
 *  row visible — centered on open, minimal adjustment while stepping. */
function scrollToActive(block: 'center' | 'nearest' = 'nearest'): void {
  const scroller = listEl.value
  const row = rows.value[active.value]
  if (!scroller || !row) return
  if (active.value === 0 && block === 'nearest') {
    scroller.scrollTop = 0
    return
  }
  const el = scroller.querySelector<HTMLElement>(`[data-nav="${CSS.escape(row.key)}"]`)
  if (!el) return
  const sr = scroller.getBoundingClientRect()
  const er = el.getBoundingClientRect()
  if (block === 'center') {
    scroller.scrollTop += er.top - sr.top - (sr.height - er.height) / 2
  } else if (er.top < sr.top) {
    scroller.scrollTop -= sr.top - er.top
  } else if (er.bottom > sr.bottom) {
    scroller.scrollTop += er.bottom - sr.bottom
  }
}

watch(
  () => props.positioned,
  (v) => {
    if (v) void nextTick(() => scrollToActive(q.value ? 'nearest' : 'center'))
  },
  { immediate: true, flush: 'post' },
)

watch(q, (val) => {
  shown.value = SHOWN
  active.value = selectedIndex()
  void nextTick(() => {
    if (val) {
      if (listEl.value) listEl.value.scrollTop = 0
    } else {
      scrollToActive('center')
    }
  })
})

watch(
  () => props.selected,
  () => {
    if (q.value) return
    const i = rows.value.findIndex((r) => r.selected)
    if (i >= 0) {
      active.value = i
      void nextTick(() => scrollToActive('nearest'))
    }
  },
)

watch(rows, (list) => {
  if (active.value >= list.length) active.value = Math.max(0, list.length - 1)
})

function syncQuery(): void {
  if (query.value.trim() !== q.value) {
    flushQuery()
    active.value = selectedIndex()
  }
}

function onKey(e: KeyboardEvent): void {
  if (e.isComposing || e.keyCode === 229) return
  if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
    syncQuery()
    const n = rows.value.length
    if (!n) return
    e.preventDefault()
    const step = e.key === 'ArrowDown' ? 1 : -1
    active.value = (active.value + step + n) % n
    void nextTick(() => scrollToActive('nearest'))
  } else if (e.key === 'Enter') {
    syncQuery()
    const row = rows.value[active.value]
    if (!row) return
    e.preventDefault()
    if (row.kind === 'lead') emit('pickLead')
    else if (row.kind === 'model') emit('pick', row.model)
    else toggleGroup(row.group)
  } else if (
    (e.key === 'ArrowLeft' || e.key === 'ArrowRight') &&
    !query.value &&
    !e.altKey &&
    !e.ctrlKey &&
    !e.metaKey &&
    !e.shiftKey
  ) {
    e.preventDefault()
    emit('step', e.key === 'ArrowRight' ? 1 : -1)
  }
}
</script>

<template>
  <div class="flex min-h-0 flex-1 flex-col gap-2">
    <div v-if="!empty" class="relative flex-none">
      <Icon
        name="search"
        :size="13"
        class="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2 text-ink-3"
      />
      <input
        v-model="query"
        autofocus
        type="search"
        class="w-full py-1.5 pl-8 text-secondary"
        :placeholder="t('settings.searchModels')"
        autocomplete="off"
        spellcheck="false"
        @keydown="onKey"
      />
    </div>

    <div ref="listEl" class="flex min-h-0 flex-1 flex-col gap-0.5 overflow-y-auto">
      <template v-if="!q && !empty && lead">
        <button
          type="button"
          data-nav="lead"
          class="flex items-center gap-2 rounded-control px-2.5 py-1.5 text-left transition-colors duration-150"
          :class="isActive('lead') ? 'bg-surface-2' : ''"
          :aria-pressed="selected === null"
          @mousemove="hover('lead')"
          @click="emit('pickLead')"
        >
          <Icon
            name="ok"
            :size="13"
            class="flex-none text-brand"
            :class="selected === null ? '' : 'invisible'"
          />
          <span class="flex min-w-0 flex-wrap items-baseline gap-x-2">
            <span
              class="min-w-0 text-secondary"
              :class="selected === null ? 'font-semibold text-ink' : 'text-ink-2'"
              >{{ lead.label }}</span
            >
            <span v-if="lead.detail" class="min-w-0 text-micro wrap-anywhere text-ink-3">{{
              lead.detail
            }}</span>
          </span>
        </button>
        <div class="mx-1 my-1 border-t border-line-soft" />
      </template>

      <template v-if="aliases.length">
        <div class="panel-head">{{ t('settings.aliases') }}</div>
        <button
          v-for="m in aliases"
          :key="m.ref"
          type="button"
          :data-nav="`alias:${m.ref}`"
          class="flex items-center gap-2 rounded-control px-2.5 py-1.5 text-left transition-colors duration-150"
          :class="isActive(`alias:${m.ref}`) ? 'bg-surface-2' : ''"
          :aria-pressed="selected === m.ref"
          @mousemove="hover(`alias:${m.ref}`)"
          @click="emit('pick', m)"
        >
          <Icon
            name="ok"
            :size="13"
            class="flex-none text-brand"
            :class="selected === m.ref ? '' : 'invisible'"
          />
          <span class="flex min-w-0 flex-wrap items-baseline gap-x-2">
            <span
              class="min-w-0 text-secondary"
              :class="selected === m.ref ? 'font-semibold text-ink' : 'text-ink-2'"
              >{{ m.name }}</span
            >
            <span class="min-w-0 text-micro wrap-anywhere text-ink-3">{{ m.target?.model }}</span>
          </span>
        </button>
      </template>

      <template v-for="group in groups.list" :key="group.key">
        <div v-if="group.key === 'pinned'" class="panel-head mt-1">{{ group.name }}</div>
        <button
          v-else
          type="button"
          :data-nav="`group:${group.key}`"
          class="panel-head mt-1 mb-0 items-center rounded-control py-1 pl-1.5 text-left transition-colors"
          :class="!q && isActive(`group:${group.key}`) ? 'bg-surface-2' : ''"
          :aria-expanded="isOpen(group)"
          :disabled="!!q"
          @mousemove="!q && hover(`group:${group.key}`)"
          @mousedown.prevent
          @click="toggleGroup(group)"
        >
          <Icon
            name="chevron"
            :size="12"
            class="flex-none text-ink-3 transition-transform duration-150"
            :class="{ 'rotate-90': isOpen(group) }"
          />
          <span class="min-w-0 truncate">{{ group.name }}</span>
          <small>{{ group.models.length }}</small>
        </button>
        <div
          v-for="m in isOpen(group) ? group.models : []"
          :key="m.ref"
          :data-nav="`${group.key}:${m.ref}`"
          class="group flex items-center gap-1 rounded-control transition-colors duration-150"
          :class="isActive(`${group.key}:${m.ref}`) ? 'bg-surface-2' : ''"
          @mousemove="hover(`${group.key}:${m.ref}`)"
        >
          <button
            type="button"
            class="flex min-w-0 flex-1 items-center gap-2 rounded-control px-2.5 py-1.5 text-left"
            :aria-pressed="selected === m.ref"
            @click="emit('pick', m)"
          >
            <Icon
              name="ok"
              :size="13"
              class="flex-none text-brand"
              :class="selected === m.ref ? '' : 'invisible'"
            />
            <span class="flex min-w-0 flex-wrap items-baseline gap-x-2">
              <span
                class="min-w-0 text-secondary"
                :class="selected === m.ref ? 'font-semibold text-ink' : 'text-ink-2'"
                >{{ m.name }}</span
              >
              <span
                v-if="idOf(m, group.key === 'pinned')"
                class="min-w-0 text-micro wrap-anywhere text-ink-3"
                >{{ idOf(m, group.key === 'pinned') }}</span
              >
            </span>
          </button>
          <button
            type="button"
            class="icon-btn relative mr-1.5 size-5 before:absolute before:-inset-1.5"
            :class="
              m.pinned
                ? ''
                : 'pointer-fine:opacity-0 pointer-fine:group-hover:opacity-100 pointer-fine:focus-visible:opacity-100'
            "
            :title="m.pinned ? t('settings.unpin') : t('settings.pin')"
            :aria-label="m.pinned ? t('settings.unpin') : t('settings.pin')"
            :aria-pressed="m.pinned"
            @mousedown.prevent
            @click.stop="togglePin(m)"
          >
            <Icon name="pin" :size="12" :class="m.pinned ? 'text-ink' : ''" />
          </button>
        </div>
      </template>
      <button
        v-if="groups.more"
        type="button"
        class="self-start rounded-control px-2.5 py-1.5 text-meta text-ink-3 transition-colors duration-150 hover:text-ink-2"
        @mousedown.prevent
        @click="shown += STEP"
      >
        {{ t('settings.showMoreMatches', { n: Math.min(STEP, groups.more), more: groups.more }) }}
      </button>

      <NoProviders v-if="empty" compact @add="emit('add')" />
      <slot name="foot" />
    </div>
  </div>
</template>
