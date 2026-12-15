<script setup lang="ts">
// One model of a provider: what the catalog knows of it, and what is set by
// hand over it (its protocol, window, output limit, efforts, image input).
// Edits go to the provider's form, saved with it.
import { computed, ref } from 'vue'
import { t } from '../../i18n'
import { rumu } from '../../lib/api'
import { EFFORTS, PROTOCOL_LABELS, protocolFor } from '../../lib/state/models'
import type { Effort } from '../../lib/generated/Effort'
import type { ModelInfo } from '../../lib/generated/ModelInfo'
import type { ModelOverride } from '../../lib/generated/ModelOverride'
import type { Protocol } from '../../lib/generated/Protocol'
import Icon from '../ui/Icon.vue'
import Popover from '../ui/Popover.vue'
import Switch from '../ui/Switch.vue'

const props = defineProps<{
  provider: string
  id: string
  /** Known already (an enabled model); else asked for when opened. */
  info?: ModelInfo
  /** What is set by hand on it, as being edited. */
  override: ModelOverride
  /** The protocols the provider has endpoints for. */
  usable: Protocol[]
  /** Its machine runs an older rumu, which takes only the protocol. */
  onlyProtocol?: boolean
}>()
const emit = defineEmits<{ change: [override: ModelOverride] }>()

/** As the kernel: the window assumed when nothing knows it. */
const UNKNOWN_WINDOW = 256_000

const fetched = ref<ModelInfo | null>(null)
const m = computed(() => props.info ?? fetched.value)

async function load(): Promise<void> {
  if (props.info || fetched.value) return
  try {
    fetched.value = await rumu.request<ModelInfo>('settings.model', {
      model: `${props.provider}/${props.id}`,
    })
  } catch {
    // Nothing known: it can still be set by hand.
  }
}

/** What it is without the override. */
const base = computed<ModelOverride>(() => m.value?.base ?? {})

/** What it runs on when not held to one. */
const auto = computed(() => protocolFor(null, m.value?.native ?? null, props.usable))

/** Set `key` to `value`; unset when it is what the model is anyway. */
function set<K extends keyof ModelOverride>(key: K, value: ModelOverride[K] | undefined): void {
  const next = { ...props.override }
  const same = JSON.stringify(value) === JSON.stringify(base.value[key])
  if (value === undefined || (key !== 'protocol' && same)) delete next[key]
  else next[key] = value
  emit('change', next)
}

function size(n: number): string {
  if (n >= 1_000_000) return `${+(n / 1_000_000).toFixed(2)}M`
  return `${Math.round(n / 1000)}K`
}

/** `200K`, `1M`, `1.05m`, `200000`; `undefined` when blank, `null` when
 *  not a size. */
function parseSize(s: string): number | undefined | null {
  const x = s.trim().toLowerCase()
  if (!x) return undefined
  const hit = /^(\d+(?:\.\d+)?)\s*([km]?)$/.exec(x)
  if (!hit) return null
  const n = Math.round(Number(hit[1]) * (hit[2] === 'm' ? 1e6 : hit[2] === 'k' ? 1e3 : 1))
  return n > 0 ? n : null
}

const limits = computed(() => [
  {
    key: 'context' as const,
    label: t('settings.context'),
    placeholder: base.value.context
      ? size(base.value.context)
      : t('settings.unknownWindow', { n: size(UNKNOWN_WINDOW) }),
  },
  {
    key: 'output' as const,
    label: t('settings.outputLimit'),
    placeholder: base.value.output ? size(base.value.output) : t('settings.unknown'),
  },
])

function setLimit(key: 'context' | 'output', e: Event): void {
  const input = e.target as HTMLInputElement
  const n = parseSize(input.value)
  if (n === null) {
    const now = props.override[key]
    input.value = now ? size(now) : ''
    return
  }
  set(key, n)
}

const efforts = computed(() => props.override.efforts ?? base.value.efforts ?? [])

function toggleEffort(e: Effort): void {
  const on = new Set(efforts.value)
  if (on.has(e)) on.delete(e)
  else on.add(e)
  set(
    'efforts',
    EFFORTS.filter((x) => on.has(x)),
  )
}

const imageInput = computed({
  get: () => props.override.image_input ?? base.value.image_input ?? true,
  set: (v: boolean) => set('image_input', v),
})

/** Whether anything but the protocol is set by hand. */
const overridden = computed(() => Object.keys(props.override).some((k) => k !== 'protocol'))

function reset(): void {
  emit('change', props.override.protocol ? { protocol: props.override.protocol } : {})
}

/** Per million tokens. */
function usd(n: number): string {
  return `$${+n.toFixed(2)} / M`
}
</script>

<template>
  <Popover :label="id" placement="left-start">
    <template #trigger="{ open, toggle }">
      <button
        type="button"
        class="icon-btn size-6"
        :class="{ 'bg-surface-2 text-ink': open }"
        :title="t('settings.modelSettings')"
        :aria-label="t('settings.modelSettings')"
        :aria-expanded="open"
        @click="(toggle(), load())"
      >
        <Icon name="settings" :size="13" />
      </button>
    </template>
    <div class="flex w-72 flex-col gap-3">
      <div class="flex min-w-0 flex-col gap-0.5">
        <span class="truncate font-semibold text-ink">{{ m?.name ?? id }}</span>
        <span class="truncate font-mono text-micro text-ink-3" :title="`${provider}/${id}`"
          >{{ provider }}/{{ id }}</span
        >
      </div>
      <p v-if="m?.known_as" class="text-meta text-ink-3 italic">
        <i18n-t keypath="settings.knownAs" scope="global" tag="span">
          <template #id>
            <span class="font-mono not-italic">{{ m.known_as }}</span>
          </template>
        </i18n-t>
      </p>
      <p v-else-if="!m?.known" class="text-meta text-ink-3 italic">
        {{ t('settings.notInCatalog') }}
      </p>

      <div v-if="!onlyProtocol" class="grid grid-cols-[auto_1fr] items-center gap-x-4 gap-y-1.5 text-meta">
        <template v-for="f in limits" :key="f.key">
          <label :for="`${id}-${f.key}`" class="text-ink-3">{{ f.label }}</label>
          <input
            :id="`${id}-${f.key}`"
            type="text"
            class="w-full font-mono text-meta tabular-nums"
            :value="override[f.key] ? size(override[f.key]!) : ''"
            :placeholder="f.placeholder"
            autocomplete="off"
            spellcheck="false"
            @change="setLimit(f.key, $event)"
            @keydown.enter="($event.target as HTMLInputElement).blur()"
          />
        </template>
        <span class="text-ink-3">{{ t('settings.effort') }}</span>
        <div class="flex flex-wrap gap-1" role="group" :aria-label="t('settings.effort')">
          <button
            v-for="e in EFFORTS"
            :key="e"
            type="button"
            class="rounded-xs border px-1 font-mono text-micro transition-colors"
            :class="efforts.includes(e) ? 'border-ink-3 text-ink' : 'border-line text-ink-3 hover:text-ink-2'"
            :aria-pressed="efforts.includes(e)"
            @click="toggleEffort(e)"
          >
            {{ e }}
          </button>
        </div>
        <span class="text-ink-3">{{ t('settings.imageInput') }}</span>
        <div><Switch v-model="imageInput" :label="t('settings.imageInput')" /></div>
        <template v-if="m?.cost">
          <span class="text-ink-3">{{ t('settings.inputCost') }}</span>
          <span class="text-ink-2 tabular-nums">{{ usd(m.cost.input) }}</span>
          <span class="text-ink-3">{{ t('settings.outputCost') }}</span>
          <span class="text-ink-2 tabular-nums">{{ usd(m.cost.output) }}</span>
        </template>
      </div>
      <button
        v-if="overridden && !onlyProtocol"
        type="button"
        class="self-start text-meta text-ink-3 transition-colors hover:text-ink-2"
        @click="reset"
      >
        {{ t('settings.resetOverrides') }}
      </button>

      <div v-if="usable.length" class="flex flex-col gap-1 border-t border-line-soft pt-2">
        <span class="field-label">{{ t('settings.protocol') }}</span>
        <div class="-mx-1.5 flex flex-col" role="radiogroup" :aria-label="t('settings.protocol')">
          <button
            v-for="p in [null, ...usable]"
            :key="p ?? ''"
            type="button"
            role="radio"
            :aria-checked="(override.protocol ?? null) === p"
            class="flex items-center gap-2 rounded-control px-1.5 py-1 text-left text-secondary transition-colors hover:bg-surface-2"
            :class="(override.protocol ?? null) === p ? 'text-ink' : 'text-ink-2'"
            @click="set('protocol', p ?? undefined)"
          >
            <Icon
              name="ok"
              :size="13"
              class="flex-none text-brand"
              :class="(override.protocol ?? null) === p ? '' : 'invisible'"
            />
            <template v-if="p">{{ PROTOCOL_LABELS[p] }}</template>
            <template v-else>
              {{ t('settings.protocolAuto') }}
              <span v-if="auto" class="text-meta text-ink-3">{{ PROTOCOL_LABELS[auto] }}</span>
            </template>
          </button>
        </div>
      </div>
    </div>
  </Popover>
</template>
