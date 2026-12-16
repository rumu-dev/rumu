<script setup lang="ts">
// A project on the projects page (`/projects/<id>`, `?new` for a new one): its
// seal and name, its charter, its inline workspaces (add a local folder or a
// remote ssh directory, reorder — the first is the default — toggle read-only,
// remove), the MCP servers and skills its sessions use besides their
// assistant's, and deleting it.
import { computed, reactive, ref, watch } from 'vue'
import { t } from '../../i18n'
import { trackItemDirty } from '../../lib/layout'
import { closePage, replacePage } from '../../lib/router'
import { refreshSettings } from '../../lib/state/models'
import {
  clearPendingPromote,
  connected,
  createProject,
  deleteProject,
  folderProjectName,
  folderWorkspaceName,
  moveSession,
  openCardWindow,
  pendingPromote,
  state,
  updateProject,
} from '../../lib/store'
import { PROJECT_TONES, projectTone, toneColor } from '../../lib/projectIcon'
import FolderPicker from '../FolderPicker.vue'
import ProjectSeal from '../brand/ProjectSeal.vue'
import CapabilityFields from '../settings/CapabilityFields.vue'
import FormFooter from '../ui/FormFooter.vue'
import Icon from '../ui/Icon.vue'
import Popover from '../ui/Popover.vue'

interface WsRow {
  name: string
  root: string
  ssh: string
  read_only: boolean
}

const form = reactive<{
  name: string
  glyph: string
  tone: string
  workspaces: WsRow[]
  private: boolean
  mcp: Record<string, string[]>
  skills: string[]
}>({
  name: '',
  glyph: '',
  tone: '',
  workspaces: [],
  private: false,
  mcp: {},
  skills: [],
})
const pristine = ref(JSON.stringify(form))
const busy = ref(false)
const error = ref('')
const pendingDelete = ref(false)
const picker = ref<InstanceType<typeof FolderPicker> | null>(null)
/** Which add-workspace inline panel is open, if any. */
const adding = ref<'folder' | 'ssh' | null>(null)
const sshDraft = reactive({ name: '', ssh: '', root: '', read_only: false })

const creating = computed(() => !!state.page?.fresh)
/** The project open on the page (none for a new one, or a stale id). */
const project = computed(() =>
  creating.value ? null : (state.projects.find((p) => p.id === state.page?.item) ?? null),
)
const dirty = computed(() => JSON.stringify(form) !== pristine.value)
trackItemDirty(dirty)
const canSave = computed(() => !busy.value && (creating.value || dirty.value) && !!form.name.trim())

/** The seal as the form has it; a new project's default tone is fixed when
 *  the form opens, since its id (what the default comes from) is not known yet. */
const seal = computed(() => ({
  id: project.value?.id ?? '',
  name: form.name || '?',
  icon: { glyph: form.glyph.trim() || undefined, tone: form.tone || undefined },
}))

function where(w: WsRow): string {
  return w.ssh ? `${w.ssh}:${w.root}` : w.root
}

/** Load the form from the open project (or a pending promotion draft when adding). */
function reset(): void {
  error.value = ''
  pendingDelete.value = false
  adding.value = null
  const p = project.value
  const promote = creating.value ? pendingPromote.value : null
  form.name = p?.name ?? promote?.name ?? ''
  form.glyph = p?.icon?.glyph ?? ''
  form.tone = p
    ? (p.icon?.tone ?? '')
    : PROJECT_TONES[Math.floor(Math.random() * (PROJECT_TONES.length - 1))]!
  const sourceWs = p?.workspaces ?? promote?.workspaces ?? []
  form.workspaces = sourceWs.map((w) => ({
    name: w.name,
    root: w.root,
    ssh: w.ssh ?? '',
    read_only: w.read_only,
  }))
  form.private = p?.private ?? false
  form.mcp = Object.fromEntries(Object.entries(p?.mcp ?? {}).map(([k, v]) => [k, [...v]]))
  form.skills = [...(p?.skills ?? [])]
  pristine.value = JSON.stringify(form)
}

/** Add the picked local folder; a new project with no name yet takes the folder's. */
function addFolder(): void {
  const root = picker.value?.path
  if (!root) return
  if (!form.workspaces.some((w) => !w.ssh && w.root === root)) {
    const taken = form.workspaces.map((w) => w.name)
    const name = folderWorkspaceName(root, taken)
    form.workspaces.push({ name, root, ssh: '', read_only: false })
  }
  if (creating.value && !form.name) form.name = folderProjectName(root)
  adding.value = null
}

function openSsh(): void {
  sshDraft.name = ''
  sshDraft.ssh = ''
  sshDraft.root = ''
  sshDraft.read_only = false
  adding.value = 'ssh'
}

function addSsh(): void {
  const root = sshDraft.root.trim()
  const ssh = sshDraft.ssh.trim()
  if (!root || !ssh) return
  const taken = form.workspaces.map((w) => w.name)
  const name = sshDraft.name.trim() || folderWorkspaceName(root, taken)
  form.workspaces.push({ name, root, ssh, read_only: sshDraft.read_only })
  if (creating.value && !form.name) form.name = folderProjectName(root)
  adding.value = null
}

function removeAt(index: number): void {
  form.workspaces.splice(index, 1)
}

/** Move one step; the first is the default. */
function move(index: number, delta: number): void {
  const to = index + delta
  if (to < 0 || to >= form.workspaces.length) return
  const [item] = form.workspaces.splice(index, 1)
  form.workspaces.splice(to, 0, item!)
}

function charter(): void {
  if (project.value) openCardWindow(project.value.id, 'about')
}

async function save(): Promise<void> {
  if (!canSave.value) return
  busy.value = true
  error.value = ''
  try {
    const icon = { glyph: form.glyph.trim() || undefined, tone: form.tone || undefined }
    const workspaces = form.workspaces.map((w) => ({
      name: w.name.trim() || undefined,
      root: w.root.trim(),
      ssh: w.ssh.trim() || undefined,
      read_only: w.read_only,
    }))
    const changes = {
      name: form.name.trim(),
      workspaces,
      icon,
      private: form.private,
      mcp: form.mcp,
      skills: form.skills,
    }
    const p = project.value
    if (p) {
      await updateProject(p.id, changes)
      reset()
    } else {
      const promote = pendingPromote.value
      const created = await createProject(changes)
      if (promote) {
        clearPendingPromote()
        await moveSession(promote.session, created.id)
        closePage()
      } else {
        replacePage(created.id)
      }
    }
  } catch (err) {
    error.value = `${t(creating.value ? 'projects.createError' : 'projects.saveError')}: ${(err as Error).message}`
  } finally {
    busy.value = false
  }
}

async function remove(): Promise<void> {
  const p = project.value
  if (!p) return
  busy.value = true
  error.value = ''
  try {
    await deleteProject(p.id)
    replacePage(null)
  } catch (err) {
    error.value = `${t('projects.deleteError')}: ${(err as Error).message}`
  } finally {
    busy.value = false
  }
}

// The form follows the open project (or a fresh promotion draft).
watch([creating, () => project.value?.id, () => pendingPromote.value?.session], reset, {
  immediate: true,
})
// The servers and skills to choose from; a page booted from its address
// mounts before the socket is up.
watch(connected, (up) => up && void refreshSettings(), { immediate: true })
</script>

<template>
  <form class="flex min-h-0 flex-1 flex-col" @submit.prevent="save">
    <div class="flex min-h-0 flex-1 flex-col gap-5 overflow-y-auto px-4 pt-5 pb-6 sm:px-6">
      <div class="flex flex-col gap-1.5">
        <div class="flex items-center gap-2">
          <label for="project-name" class="field-label">{{ t('projects.name') }}</label>
          <button
            v-if="project"
            type="button"
            class="-mr-1.5 ml-auto flex items-center gap-1 rounded-control px-1.5 py-0.5 text-meta font-semibold text-ink-3 transition-colors duration-150 hover:bg-surface-2 hover:text-ink"
            @click="charter"
          >
            <Icon name="note" :size="12" />
            {{ t('projects.charter') }}
          </button>
        </div>
        <div class="flex items-center gap-2.5">
          <Popover :label="t('projects.icon')" placement="bottom-start" menu>
            <template #trigger="{ open, toggle }">
              <button
                type="button"
                class="seal-btn group relative flex-none rounded-[11px] outline-none focus-visible:ring-3 focus-visible:ring-brand/30"
                :title="t('projects.icon')"
                :aria-label="t('projects.icon')"
                :aria-expanded="open"
                @click="toggle"
              >
                <ProjectSeal :project="seal" :size="36" />
                <span
                  class="absolute -right-1 -bottom-1 flex size-4 items-center justify-center rounded-full bg-surface text-ink-3 shadow-soft transition-colors group-hover:text-ink"
                >
                  <Icon name="edit" :size="10" />
                </span>
              </button>
            </template>
            <div class="flex flex-col gap-2.5 p-1.5">
              <div
                class="flex items-center justify-between"
                role="radiogroup"
                :aria-label="t('projects.tone')"
              >
                <button
                  v-for="tone in PROJECT_TONES"
                  :key="tone"
                  type="button"
                  role="radio"
                  class="swatch"
                  :style="{ '--tone': toneColor(tone) }"
                  :aria-checked="projectTone(seal) === tone"
                  :title="t(`projects.tones.${tone}`)"
                  :aria-label="t(`projects.tones.${tone}`)"
                  @click="form.tone = tone"
                />
              </div>
              <div class="flex items-center gap-2">
                <input
                  v-model="form.glyph"
                  type="text"
                  maxlength="4"
                  class="w-12 flex-none text-center font-card"
                  :placeholder="Array.from(form.name)[0]?.toUpperCase() ?? ''"
                  :title="t('projects.glyph')"
                  :aria-label="t('projects.glyph')"
                  autocomplete="off"
                  spellcheck="false"
                />
                <button
                  v-if="form.glyph || (project && form.tone)"
                  type="button"
                  class="ml-auto rounded-control px-1.5 py-0.5 text-meta font-semibold text-ink-3 transition-colors hover:bg-surface-2 hover:text-ink"
                  @click="((form.glyph = ''), project && (form.tone = ''))"
                >
                  {{ t('projects.resetIcon') }}
                </button>
              </div>
            </div>
          </Popover>
          <input
            id="project-name"
            v-model.trim="form.name"
            type="text"
            class="w-full"
            maxlength="80"
            autocomplete="off"
            spellcheck="false"
          />
        </div>
      </div>

      <label class="flex items-center gap-2 text-secondary">
        <input v-model="form.private" type="checkbox" />
        {{ t('projects.private') }}
        <span class="text-micro text-ink-3">{{ t('projects.privateHint') }}</span>
      </label>

      <div class="flex flex-col gap-1.5">
        <span class="field-label">{{ t('projects.workspaces') }}</span>

        <div class="flex flex-col gap-1">
          <div
            v-for="(w, i) in form.workspaces"
            :key="`${w.ssh}:${w.root}:${i}`"
            class="group flex items-center gap-2 rounded-control border border-line-soft px-2.5 py-1.5"
          >
            <span
              v-if="i === 0"
              class="flex-none rounded-xs bg-surface-2 px-1 text-micro font-semibold text-ink-3"
              >{{ t('projects.default') }}</span
            >
            <input
              v-model.trim="w.name"
              type="text"
              class="w-24 flex-none !border-transparent !bg-transparent !px-1 !py-0.5 font-card text-secondary focus:!border-line focus:!bg-surface"
              autocomplete="off"
              spellcheck="false"
            />
            <span class="min-w-0 flex-1 truncate font-card text-micro text-ink-3">{{ where(w) }}</span>
            <label
              class="flex flex-none items-center gap-1 text-micro text-ink-3"
              :title="t('workspaces.readOnly')"
            >
              <input v-model="w.read_only" type="checkbox" />
              {{ t('projects.readOnlyShort') }}
            </label>
            <button
              type="button"
              class="icon-btn size-6 flex-none text-ink-3 disabled:opacity-30"
              :title="t('projects.moveUp')"
              :aria-label="t('projects.moveUp')"
              :disabled="i === 0"
              @click="move(i, -1)"
            >
              <Icon name="up" :size="12" />
            </button>
            <button
              type="button"
              class="icon-btn size-6 flex-none text-ink-3 disabled:opacity-30"
              :title="t('projects.moveDown')"
              :aria-label="t('projects.moveDown')"
              :disabled="i === form.workspaces.length - 1"
              @click="move(i, 1)"
            >
              <Icon name="up" :size="12" class="rotate-180" />
            </button>
            <button
              type="button"
              class="icon-btn size-6 flex-none"
              :title="t('projects.removeWorkspace')"
              :aria-label="t('projects.removeWorkspace')"
              @click="removeAt(i)"
            >
              <Icon name="close" :size="12" />
            </button>
          </div>
          <p v-if="!form.workspaces.length" class="px-1 text-meta text-ink-3">
            {{ t('projects.noWorkspaces') }}
          </p>
        </div>

        <div v-if="adding === 'folder'" class="flex flex-col gap-2">
          <FolderPicker ref="picker" start="~" class="max-h-64" />
          <div class="flex justify-end gap-2">
            <button type="button" class="btn" @click="adding = null">
              {{ t('common.cancel') }}
            </button>
            <button type="button" class="btn btn-primary" :disabled="!picker?.path" @click="addFolder">
              {{ t('projects.addFolderConfirm') }}
            </button>
          </div>
        </div>
        <div
          v-else-if="adding === 'ssh'"
          class="flex flex-col gap-2.5 rounded-control border border-line-soft p-3"
        >
          <div class="grid grid-cols-2 gap-2">
            <input
              v-model.trim="sshDraft.ssh"
              type="text"
              :placeholder="t('projects.sshHostPlaceholder')"
              autocomplete="off"
              spellcheck="false"
            />
            <input
              v-model.trim="sshDraft.name"
              type="text"
              :placeholder="t('projects.workspaceNamePlaceholder')"
              autocomplete="off"
              spellcheck="false"
            />
          </div>
          <input
            v-model.trim="sshDraft.root"
            type="text"
            class="font-card"
            :placeholder="t('projects.sshRootPlaceholder')"
            autocomplete="off"
            spellcheck="false"
          />
          <div class="flex items-center justify-between gap-2">
            <label class="flex items-center gap-1.5 text-meta text-ink-2">
              <input v-model="sshDraft.read_only" type="checkbox" />
              {{ t('workspaces.readOnly') }}
            </label>
            <div class="flex gap-2">
              <button type="button" class="btn" @click="adding = null">
                {{ t('common.cancel') }}
              </button>
              <button
                type="button"
                class="btn btn-primary"
                :disabled="!sshDraft.ssh.trim() || !sshDraft.root.trim()"
                @click="addSsh"
              >
                {{ t('projects.addFolderConfirm') }}
              </button>
            </div>
          </div>
        </div>
        <div v-else class="flex items-center gap-2">
          <button type="button" class="btn flex-none" @click="adding = 'folder'">
            <Icon name="plus" :size="13" />
            {{ t('projects.addFolder') }}
          </button>
          <button type="button" class="btn flex-none" @click="openSsh">
            <Icon name="plus" :size="13" />
            {{ t('projects.addSsh') }}
          </button>
        </div>
      </div>

      <CapabilityFields v-model:mcp="form.mcp" v-model:skills="form.skills" />
    </div>

    <FormFooter
      v-model:confirming="pendingDelete"
      submit
      :submit-label="creating ? t('projects.create') : t('common.save')"
      :can-save="canSave"
      :busy="busy"
      :discardable="dirty && !!project"
      :deletable="!!project"
      :name="project?.name"
      :error="error"
      @discard="reset"
      @delete="remove"
    />
  </form>
</template>

<style scoped>
.swatch {
  width: 1.375rem;
  height: 1.375rem;
  border-radius: 999px;
  background: var(--tone);
  box-shadow:
    0 0 0 2px var(--surface),
    0 0 0 3px transparent;
  transition:
    box-shadow 0.15s,
    scale 0.15s var(--ease-spring);
}

.swatch:hover {
  scale: 1.1;
}

.swatch[aria-checked='true'] {
  box-shadow:
    0 0 0 2px var(--surface),
    0 0 0 3.5px var(--tone);
}

.swatch:focus-visible {
  outline: 2px solid var(--brand);
  outline-offset: 3px;
}
</style>
