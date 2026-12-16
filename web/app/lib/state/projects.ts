// Project decks and the landing picks a new session starts with. A project is
// a deck (`project: true`) plus an ordered list of inline workspaces (the
// first is its default). Sessions start unassigned with the default assistant
// unless explicitly started inside a project; moving one is a branch marker
// (`session.move`).

import { computed, ref } from 'vue'
import { t } from '../../i18n'
import { rumu } from '../api'
import { DECK_NAME_MAX } from '../deckName'
import { openPage } from '../router'
import type { DeckIcon, Project, SessionId, Workspace } from '../types'
import { isUnseen } from './derived'
import { state } from './state'
import { toast } from './ui'

/** Every project deck, sorted by name. */
export async function refreshProjects(): Promise<Project[]> {
  state.projects = await rumu.request<Project[]>('project.list')
  return state.projects
}

/** One inline workspace entry sent to `project.create` / `project.update`. */
export type WorkspaceInput = {
  name?: string
  root: string
  ssh?: string
  read_only?: boolean
}

/** What a project's form sets: its name, seal (an empty one clears it),
 *  privacy, ordered inline workspaces, and the MCP servers and skills its
 *  sessions use besides their assistant's. */
export type ProjectChanges = {
  name?: string
  icon?: DeckIcon
  workspaces?: WorkspaceInput[]
  private?: boolean
  mcp?: Record<string, string[]>
  skills?: string[]
}

export async function createProject(changes: ProjectChanges & { name: string }): Promise<Project> {
  const res = await rumu.request<{ project: Project }>('project.create', changes)
  await refreshProjects()
  return res.project
}

/** Change a project: each field given is set. */
export async function updateProject(id: string, changes: ProjectChanges): Promise<Project> {
  const res = await rumu.request<{ project: Project }>('project.update', { id, ...changes })
  await refreshProjects()
  return res.project
}

/** Delete a project deck; its inline workspaces go with it. */
export async function deleteProject(id: string): Promise<void> {
  await rumu.request('library.deck_delete', { id })
  await refreshProjects()
}

/** Move a session into a project, or out of its project (`null`). When
 *  `declineAuto` is set alongside `null`, the branch records `project.declined`
 *  so automatic project attachment stays off on it. */
export async function moveSession(
  session: SessionId,
  project: string | null,
  declineAuto = false,
): Promise<void> {
  const entry = state.sessions.find((s) => s.id === session)
  const before = entry?.project
  // The move's own markers are nothing new to the user who made it.
  const seen = !!entry && !isUnseen(entry)
  setSessionProject(session, project)
  try {
    await rumu.request('session.move', {
      session,
      project,
      ...(declineAuto ? { decline_auto: true } : {}),
    })
    if (seen) await rumu.request('session.seen', { session })
  } catch (err) {
    setSessionProject(session, before ?? null)
    toast('error', t('errors.moveSession'), (err as Error).message)
  }
}

function setSessionProject(session: SessionId, project: string | null): void {
  const entry = state.sessions.find((s) => s.id === session)
  if (!entry) return
  if (project) entry.project = project
  else delete entry.project
}

// ---- promote session to project ----

export interface PromoteDraft {
  session: SessionId
  name: string
  workspaces: Workspace[]
}

/** Pending promotion draft opened from an unassigned session's header; once
 *  created, `ProjectForm` moves `session` into the new project and clears this. */
export const pendingPromote = ref<PromoteDraft | null>(null)

export function startPromoteSession(session: SessionId, title: string, adHoc?: Workspace | null): void {
  const workspaces: Workspace[] = adHoc
    ? [
        {
          ...adHoc,
          name: folderWorkspaceName(adHoc.root, []),
        },
      ]
    : []
  const rawName = adHoc ? folderProjectName(adHoc.root) : sanitizeProjectName(title)
  pendingPromote.value = { session, name: rawName, workspaces }
  openPage('projects', null, true)
}

export function clearPendingPromote(): void {
  pendingPromote.value = null
}

// ---- landing picks (ephemeral: default is unassigned + default assistant) ----

const pickedProject = ref<string | null>(null)
const pickedAssistant = ref<string | null>(null)

function defaultAssistantId(): string {
  return state.assistants.find((a) => a.default)?.id ?? ''
}

/** The project a new session starts in (`null`: unassigned by default). */
export const landingProject = computed<string | null>(() => {
  const wanted = pickedProject.value
  return wanted && state.projects.some((p) => p.id === wanted) ? wanted : null
})

/** The assistant a new session runs as: explicitly picked, else the default assistant. */
export const landingAssistant = computed<string>(() => {
  const wanted = pickedAssistant.value ?? defaultAssistantId()
  return state.assistants.some((a) => a.id === wanted) ? wanted : defaultAssistantId()
})

export function chooseLandingProject(project: string | null): void {
  pickedProject.value = project
}

export function chooseLandingAssistant(assistant: string | null): void {
  pickedAssistant.value = assistant || null
}

/** Reset landing picks back to zero-friction defaults (unassigned + default assistant). */
export function resetLandingPicks(): void {
  pickedProject.value = null
  pickedAssistant.value = null
}

// ---- names from folders ----

const WORKSPACE_NAME = /^[a-z][a-z0-9.-]+$/

function folderBase(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).pop() ?? ''
}

/** `name`, or `name-2`, `name-3`, … when it is taken. */
function unique(name: string, taken: (n: string) => boolean): string {
  let out = name
  for (let i = 2; taken(out); i++) out = `${name}-${i}`
  return out
}

/** The workspace name a folder suggests: lowercased, every invalid character
 *  folded to `-` (an unusable name becomes `ws`), not in `taken`. */
export function folderWorkspaceName(path: string, taken: string[]): string {
  const name = folderBase(path)
    .toLowerCase()
    .replace(/[^a-z0-9.-]+/g, '-')
  return unique(WORKSPACE_NAME.test(name) ? name : 'ws', (n) => taken.includes(n))
}

function sanitizeProjectName(raw: string): string {
  const clean = raw.replace(/[\u0000-\u001f\u007f]+/g, ' ').trim()
  const name = Array.from(clean).slice(0, DECK_NAME_MAX).join('') || 'project'
  const taken = (n: string) =>
    state.projects.some((p) => p.name.toLowerCase() === n.toLowerCase()) ||
    state.assistants.some((a) => a.name.toLowerCase() === n.toLowerCase())
  return unique(name, taken)
}

/** The project name a folder suggests: its base name, not taken by a known
 *  project or assistant. */
export function folderProjectName(path: string): string {
  return sanitizeProjectName(folderBase(path))
}
