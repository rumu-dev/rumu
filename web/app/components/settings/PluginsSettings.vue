<script setup lang="ts">
// External plugins: explicit commands, installed npm packages (via pnpm), or
// single files auto-discovered under `RUMU_HOME/plugins/`. Each can be enabled
// or disabled, configured via its JSON Schema settings form, restarted, or
// inspected (tools, hooks, `@rumu` mount, recent stderr logs).
import { computed, onBeforeUnmount, reactive, ref, watchEffect } from 'vue'
import { t } from '../../i18n'
import { rumu } from '../../lib/api'
import { layout } from '../../lib/layout'
import { SWAP } from '../../lib/motion'
import { editSettings, models } from '../../lib/state/models'
import { joinArgs, splitArgs } from '../../lib/util'
import type { PluginInfo } from '../../lib/generated/PluginInfo'
import FormFooter from '../ui/FormFooter.vue'
import Icon from '../ui/Icon.vue'
import Select from '../ui/Select.vue'
import Switch from '../ui/Switch.vue'

type Value = string | number | boolean

interface Form {
  name: string
  command: string
  cwd: string
  enabled: boolean
  settings: Record<string, Value>
}

/** One property of a plugin's settings schema. */
interface Field {
  key: string
  type: 'string' | 'integer' | 'number' | 'boolean'
  title: string
  description?: string
  default?: Value
  enum?: string[]
  minimum?: number
  maximum?: number
}

const plugins = computed(() => models.settings?.plugins ?? [])

/** The open plugin's name; `''` adds a command plugin. */
const editing = ref<string | null>(null)
const form = reactive<Form>(blank())
const pristine = ref('')
const saved = computed(() => plugins.value.find((p) => p.name === editing.value) ?? null)
const isNew = computed(() => editing.value === '')
const isCommand = computed(() => isNew.value || saved.value?.source === 'command')
const dirty = computed(() => JSON.stringify(form) !== pristine.value)
const busy = ref(false)
const pendingDelete = ref(false)
const pkgSpec = ref('')

watchEffect(() => (layout.settingsBusy = busy.value))
onBeforeUnmount(() => (layout.settingsBusy = false))

watchEffect(() => {
  const root = { label: t('settings.plugins'), go: () => (editing.value = null) }
  layout.settingsTrail =
    editing.value === null
      ? []
      : [root, { label: isNew.value ? t('settings.addPlugin') : (editing.value ?? '') }]
})
onBeforeUnmount(() => (layout.settingsTrail = []))

function blank(): Form {
  return { name: '', command: '', cwd: '', enabled: true, settings: {} }
}

/** The fields the open plugin's schema describes. */
const fields = computed<Field[]>(() => {
  const props = (saved.value?.schema?.properties ?? {}) as Record<string, Partial<Field>>
  return Object.entries(props).flatMap(([key, f]) =>
    f && ['string', 'integer', 'number', 'boolean'].includes(f.type ?? '')
      ? [{ ...f, key, type: f.type!, title: f.title ?? key }]
      : [],
  )
})

/** What the form holds for each field: the stored value, else the default. */
function settingsOf(p: PluginInfo): Record<string, Value> {
  const out: Record<string, Value> = {}
  const props = (p.schema?.properties ?? {}) as Record<string, Partial<Field>>
  for (const [key, f] of Object.entries(props)) {
    const v = (p.settings[key] ?? f?.default) as Value | undefined
    if (v !== undefined) out[key] = v
  }
  return out
}

function open(p: PluginInfo | null): void {
  pendingDelete.value = false
  editing.value = p?.name ?? ''
  Object.assign(
    form,
    p
      ? {
          name: p.name,
          command: joinArgs(p.command),
          cwd: p.cwd ?? '',
          enabled: p.enabled,
          settings: settingsOf(p),
        }
      : blank(),
  )
  pristine.value = JSON.stringify(form)
}

function setNumber(f: Field, raw: string): void {
  const n = f.type === 'integer' ? parseInt(raw, 10) : parseFloat(raw)
  if (Number.isNaN(n)) delete form.settings[f.key]
  else form.settings[f.key] = n
}

const nameValid = computed(() => /^[A-Za-z0-9_-]{1,64}$/.test(form.name.trim()))
const nameTaken = computed(() => isNew.value && plugins.value.some((p) => p.name === form.name.trim()))
const canSave = computed(
  () =>
    !busy.value &&
    nameValid.value &&
    !nameTaken.value &&
    (!isCommand.value || splitArgs(form.command).length > 0) &&
    (isNew.value || dirty.value),
)

async function save(): Promise<void> {
  if (!canSave.value) return
  busy.value = true
  const name = form.name.trim()
  const ok = await editSettings('settings.set_plugin', {
    name,
    ...(isCommand.value && {
      command: splitArgs(form.command),
      cwd: form.cwd.trim() || null,
    }),
    enabled: form.enabled,
    ...(fields.value.length && { settings: form.settings }),
  })
  const p = ok ? plugins.value.find((x) => x.name === name) : undefined
  if (p) open(p)
  busy.value = false
}

async function toggleEnabled(p: PluginInfo, enabled: boolean): Promise<void> {
  busy.value = true
  await editSettings('settings.set_plugin_enabled', { name: p.name, enabled })
  busy.value = false
}

async function installPkg(): Promise<void> {
  const spec = pkgSpec.value.trim()
  if (!spec || busy.value) return
  busy.value = true
  const ok = await editSettings('settings.install_plugin', { spec })
  if (ok) pkgSpec.value = ''
  busy.value = false
}

async function updatePkg(p: PluginInfo): Promise<void> {
  if (busy.value) return
  busy.value = true
  const ok = await editSettings('settings.update_plugin', { name: p.name })
  const fresh = ok ? plugins.value.find((x) => x.name === p.name) : undefined
  if (fresh && editing.value === p.name) open(fresh)
  busy.value = false
}

async function remove(): Promise<void> {
  if (!saved.value) return
  busy.value = true
  const ok = await editSettings('settings.remove_plugin', { name: saved.value.name })
  busy.value = false
  if (ok) editing.value = null
}

function restart(p: PluginInfo): void {
  void rumu.request('settings.restart_plugin', { name: p.name })
}

function summaryOf(p: PluginInfo): string {
  if (p.package) return p.version ? `${p.package}@${p.version}` : p.package
  return p.command.join(' ')
}

function statusClass(p: PluginInfo): string {
  return p.status === 'failed' ? 'text-danger' : p.status === 'running' ? 'text-ink-2' : 'text-ink-3'
}
</script>

<template>
  <div class="flex min-h-0 flex-1 flex-col">
    <div class="flex min-h-0 flex-1 flex-col gap-5 overflow-y-auto px-4 pt-5 pb-6 sm:px-6">
      <Transition v-bind="SWAP" mode="out-in">
        <!-- the list -->
        <div v-if="editing === null" class="flex flex-col gap-3">
          <div class="flex flex-col gap-2">
            <p v-if="!plugins.length" class="text-meta text-ink-3">{{ t('settings.noPlugins') }}</p>
            <div
              v-for="p in plugins"
              :key="p.name"
              class="flex items-center gap-3 rounded-card border border-line-soft bg-surface px-3 py-2.5 transition-colors hover:bg-surface-2"
            >
              <button type="button" class="flex min-w-0 flex-1 items-center gap-3 text-left" @click="open(p)">
                <span class="font-mono font-semibold text-ink">{{ p.name }}</span>
                <span class="rounded-xs border border-line px-1 font-mono text-micro text-ink-3">{{
                  t(`settings.pluginSource_${p.source}`)
                }}</span>
                <span class="min-w-0 flex-1 truncate font-mono text-micro text-ink-3">{{
                  summaryOf(p)
                }}</span>
                <span class="flex-none text-meta" :class="statusClass(p)">{{
                  t(`settings.plugin_${p.status}`)
                }}</span>
              </button>
              <Switch
                :model-value="p.enabled"
                :label="p.name"
                :disabled="busy"
                @update:model-value="toggleEnabled(p, $event)"
              />
              <button type="button" class="icon-btn size-6 flex-none" @click="open(p)">
                <Icon name="chevron" :size="12" class="text-ink-3" />
              </button>
            </div>
          </div>

          <form class="flex items-center gap-2 pt-1" @submit.prevent="installPkg">
            <input
              v-model="pkgSpec"
              type="text"
              class="min-w-0 flex-1 font-mono text-meta"
              :placeholder="t('settings.pluginPackage')"
              :disabled="busy"
              autocomplete="off"
              spellcheck="false"
            />
            <button type="submit" class="btn" :disabled="busy || !pkgSpec.trim()">
              {{ t('settings.installPlugin') }}
            </button>
            <button type="button" class="btn" :disabled="busy" @click="open(null)">
              <Icon name="plus" :size="13" />
              {{ t('settings.addPlugin') }}
            </button>
          </form>
        </div>

        <!-- the plugin's form -->
        <form v-else class="flex flex-col gap-5" @submit.prevent="save">
          <label v-if="isNew" class="flex flex-col gap-1.5">
            <span class="field-label">{{ t('settings.mcpName') }}</span>
            <input
              v-model="form.name"
              type="text"
              class="w-full font-mono text-meta"
              placeholder="scratch-path"
              autocomplete="off"
              spellcheck="false"
            />
            <span v-if="form.name.trim() && !nameValid" class="field-hint text-danger">{{
              t('settings.mcpNameInvalid')
            }}</span>
            <span v-else-if="nameTaken" class="field-hint text-danger">{{ t('settings.mcpNameTaken') }}</span>
          </label>

          <div v-if="!isNew" class="flex items-center justify-between gap-3">
            <span class="field-label">{{ t('settings.pluginEnabled') }}</span>
            <Switch v-model="form.enabled" :label="t('settings.pluginEnabled')" />
          </div>

          <template v-if="isCommand">
            <label class="flex flex-col gap-1.5">
              <span class="field-label">{{ t('settings.mcp_command') }}</span>
              <input
                v-model="form.command"
                type="text"
                class="w-full font-mono text-meta"
                placeholder="node plugins/dice/dist/index.js"
                autocomplete="off"
                spellcheck="false"
              />
            </label>

            <label class="flex flex-col gap-1.5">
              <span class="field-label">{{ t('settings.pluginCwd') }}</span>
              <input
                v-model="form.cwd"
                type="text"
                class="w-full font-mono text-meta"
                placeholder="RUMU_HOME"
                autocomplete="off"
                spellcheck="false"
              />
            </label>
          </template>

          <div v-else-if="saved?.source === 'package'" class="flex items-center gap-3">
            <span class="field-label">{{ t('settings.pluginPackage') }}</span>
            <span class="min-w-0 flex-1 truncate font-mono text-meta text-ink-2">{{ summaryOf(saved) }}</span>
            <button type="button" class="btn" :disabled="busy" @click="updatePkg(saved)">
              {{ t('settings.pluginUpdate') }}
            </button>
          </div>

          <div v-else-if="saved?.source === 'file'" class="flex flex-col gap-1">
            <span class="field-label">{{ t('settings.pluginSource_file') }}</span>
            <span class="font-mono text-meta text-ink-2">{{ saved.command.join(' ') }}</span>
          </div>

          <!-- the settings its schema describes -->
          <div v-if="fields.length" class="flex flex-col gap-4">
            <span class="field-label">{{ t('settings.pluginSettings') }}</span>
            <div v-for="f in fields" :key="f.key" class="flex flex-col gap-1.5">
              <span class="flex items-center gap-3">
                <span class="min-w-0 flex-1 text-meta text-ink-2" :title="f.description">{{ f.title }}</span>
                <Switch
                  v-if="f.type === 'boolean'"
                  :model-value="!!form.settings[f.key]"
                  :label="f.title"
                  @update:model-value="form.settings[f.key] = $event"
                />
                <Select
                  v-else-if="f.enum"
                  :model-value="String(form.settings[f.key] ?? '')"
                  :options="f.enum.map((v) => ({ value: v, label: v }))"
                  :label="f.title"
                  @update:model-value="form.settings[f.key] = $event"
                />
                <input
                  v-else-if="f.type !== 'string'"
                  type="number"
                  class="w-32 font-mono text-meta"
                  :value="form.settings[f.key]"
                  :min="f.minimum"
                  :max="f.maximum"
                  :step="f.type === 'integer' ? 1 : 'any'"
                  @input="setNumber(f, ($event.target as HTMLInputElement).value)"
                />
              </span>
              <input
                v-if="f.type === 'string' && !f.enum"
                v-model="form.settings[f.key]"
                type="text"
                class="w-full text-meta"
                autocomplete="off"
                spellcheck="false"
              />
            </div>
          </div>

          <!-- the saved plugin's process -->
          <div v-if="saved" class="flex flex-col gap-2">
            <div class="flex items-center gap-2">
              <span class="field-label">{{ t('settings.pluginStatus') }}</span>
              <span class="text-meta" :class="statusClass(saved)">{{
                t(`settings.plugin_${saved.status}`)
              }}</span>
              <button
                type="button"
                class="icon-btn ml-auto size-7"
                :title="t('settings.restart')"
                :aria-label="t('settings.restart')"
                :disabled="saved.status === 'starting' || saved.status === 'disabled'"
                @click="restart(saved)"
              >
                <Icon name="regenerate" :size="13" :class="{ 'animate-spin': saved.status === 'starting' }" />
              </button>
            </div>
            <pre
              v-if="saved.error"
              class="max-h-48 overflow-auto rounded-control border border-danger/30 bg-danger-soft px-3 py-2 font-mono text-micro whitespace-pre-wrap text-danger"
              >{{ saved.error }}</pre>
            <div
              v-if="saved.tools.length || saved.hooks.length || saved.mount"
              class="flex flex-wrap gap-1.5 font-mono text-micro"
            >
              <span
                v-if="saved.mount"
                class="rounded-xs border border-brand/40 bg-brand/5 px-1 text-ink-2"
                :title="`${t('settings.pluginMount')}: ${saved.mount.about}`"
                >@rumu:/{{ saved.mount.root }}</span
              >
              <span
                v-for="tool in saved.tools"
                :key="`t:${tool}`"
                class="rounded-xs border border-line px-1 text-ink-2"
                >{{ tool }}</span
              >
              <span
                v-for="hook in saved.hooks"
                :key="`h:${hook}`"
                class="rounded-xs border border-dashed border-line px-1 text-ink-3"
                :title="t('settings.pluginHook')"
                >{{ hook }}</span
              >
            </div>
            <div v-if="saved.logs?.length" class="flex flex-col gap-1 pt-1">
              <span class="field-label">{{ t('settings.pluginLogs') }}</span>
              <pre
                class="max-h-40 overflow-auto rounded-control border border-line-soft bg-surface-2 px-3 py-2 font-mono text-micro whitespace-pre-wrap text-ink-2"
                >{{ saved.logs.join('\n') }}</pre>
            </div>
          </div>
        </form>
      </Transition>
    </div>

    <Transition
      enter-active-class="transition-opacity duration-150 ease-soft"
      enter-from-class="opacity-0"
      leave-active-class="transition-opacity duration-150 ease-soft"
      leave-to-class="opacity-0"
    >
      <FormFooter
        v-if="editing !== null"
        v-model:confirming="pendingDelete"
        :submit-label="isNew ? t('settings.add') : t('common.save')"
        :can-save="canSave"
        :busy="busy"
        :discardable="dirty && !!saved"
        :deletable="!!saved && saved.source !== 'file'"
        :name="saved?.name"
        @save="save"
        @discard="saved && open(saved)"
        @delete="remove"
      />
    </Transition>
  </div>
</template>
