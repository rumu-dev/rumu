// Derived (read-only) views over the shared state.

import { computed } from 'vue'
import { rumu } from '../api'
import type { Branch, BranchId, Node, NodeId, SessionInfo, TaskInfo } from '../types'
import type { SessionStatus } from '../generated/SessionStatus'
import type { TurnError } from '../generated/TurnError'
import { TURN_ERROR_TAG } from '../types'
import type { DeltaBuffer } from './state'
import { state } from './state'

export const connected = rumu.connected

export const sortedSessions = computed(() => [...state.sessions].sort((a, b) => b.touched_at - a.touched_at))

/** Did the session change since the user last looked at it? */
export function isUnseen(s: SessionInfo): boolean {
  return s.seen_at != null && s.updated_at > s.seen_at
}

/** What the session is doing, as the server last said (`session.updated`
 *  reaches every client, whatever session it watches). */
export function sessionStatus(s: SessionInfo): SessionStatus {
  return s.status ?? 'idle'
}

/** Does the session need the user: a decision waiting on them, or a turn
 *  that finished or failed since they last looked at it. */
export function needsYou(s: SessionInfo): boolean {
  const status = sessionStatus(s)
  return status === 'waiting' || ((status === 'idle' || status === 'failed') && isUnseen(s))
}

export const currentBranch = computed<Branch | null>(() =>
  state.mainBranch ? (state.branches[state.mainBranch] ?? null) : null,
)

/** Bounds a walk up the tree (a cycle would be a bug; a long session's
 *  path is tens of thousands of nodes). */
export const WALK_LIMIT = 1_000_000

/** Look up a loaded node across main-line (`state.nodes`) and sub-agent
 *  (`state.subNodes`) stores. Main-line-only derivations read `state.nodes`
 *  directly so they never depend on sub-agent traffic. */
export function nodeById(id: NodeId | null | undefined): Node | undefined {
  if (!id) return undefined
  return state.nodes[id] ?? state.subNodes[id]
}

/** Whether `branch` stores its own nodes in `state.subNodes` rather than
 *  `state.nodes` (sub-agents and side questions asked off sub-agents). */
export function isSubBranch(branch: BranchId | null | undefined): boolean {
  if (!branch) return false
  let b = state.branches[branch]
  for (let guard = 0; b && guard++ < 100;) {
    if (b.kind.type === 'agent') return true
    if (b.kind.type === 'side') b = state.branches[b.kind.parent_branch]
    else return false
  }
  return false
}

/** root → head of `b`, as far as it is loaded (the main line: up to
 *  `state.lineEnd` when that is set); with `stop`, only the nodes after
 *  that one. */
export function pathOf(b: Branch | null | undefined, stop?: NodeId | null): Node[] {
  if (!b) return []
  const out: Node[] = []
  const isMain = b.id === state.mainBranch
  let cur: NodeId | null | undefined = isMain && state.lineEnd ? state.lineEnd : b.head
  let guard = 0
  if (isMain) {
    while (cur && cur !== stop && state.nodes[cur] && guard++ < WALK_LIMIT) {
      const n: Node = state.nodes[cur]
      out.push(n)
      cur = n.parent
    }
  } else {
    while (cur && cur !== stop && guard++ < WALK_LIMIT) {
      const n: Node | undefined = state.subNodes[cur] ?? state.nodes[cur]
      if (!n) break
      out.push(n)
      cur = n.parent
    }
  }
  return out.reverse()
}

/** root → head for the main line: its loaded end, all of it once loaded. */
export const pathNodes = computed<Node[]>(() => pathOf(currentBranch.value))

/** The main line goes back further than is loaded (`loadEarlier`). */
export const hasEarlier = computed(() => !!pathNodes.value[0]?.parent)

/** The main line goes on past what is loaded (`loadLater`). */
export const hasLater = computed(() => !!state.lineEnd)

/** Each prompt on the loaded main line, by node: its turn number along
 *  the whole line (1-based). Counted from the root once that is loaded,
 *  else from a window's first node with a known count; empty when there is
 *  none (an older server). */
export const turnNumbers = computed(() => {
  const path = pathNodes.value
  const out = new Map<NodeId, number>()
  let base: number | null = path[0] && !path[0].parent ? 0 : null
  if (base === null) {
    let users = 0
    for (const n of path) {
      const known = state.turnsBefore[n.id]
      if (known !== undefined) {
        base = known - users
        break
      }
      if (n.body.type === 'user') users++
    }
  }
  if (base === null) return out
  let k = base
  for (const n of path) if (n.body.type === 'user') out.set(n.id, ++k)
  return out
})

/** How many turns the main line has: counted when its end is loaded. */
export const turnCount = computed<number | null>(() => {
  if (state.lineEnd) return state.turnsTotal
  let last: number | null = null
  for (const n of turnNumbers.value.values()) last = n
  return last ?? state.turnsTotal
})

/** call_id → ToolCall, from the assistant nodes in `nodes` (for pairing results). */
export function callsOf(nodes: Node[]): Map<string, { call: ToolCallLike; node: Node }> {
  const map = new Map<string, { call: ToolCallLike; node: Node }>()
  for (const n of nodes) {
    if (n.body.type === 'assistant') {
      for (const c of n.body.tool_calls) map.set(c.call_id, { call: c, node: n })
    }
  }
  return map
}

export const callsOnPath = computed(() => callsOf(pathNodes.value))
type ToolCallLike = { call_id: string; name: string; args: unknown }

/** Every call in the main-line tree, by call_id. */
const callsInMain = computed(() => {
  const map = new Map<string, ToolCallLike>()
  for (const n of Object.values(state.nodes)) {
    if (n.body.type !== 'assistant') continue
    for (const c of n.body.tool_calls) map.set(c.call_id, c)
  }
  return map
})

/** Every call in loaded sub-agent trees, by call_id (computed separately so
 *  sub-agent updates never invalidate `callsInMain`). */
const callsInSub = computed(() => {
  const map = new Map<string, ToolCallLike>()
  for (const n of Object.values(state.subNodes)) {
    if (n.body.type !== 'assistant') continue
    for (const c of n.body.tool_calls) map.set(c.call_id, c)
  }
  return map
})

export function callById(call_id: string): ToolCallLike | null {
  return callsInMain.value.get(call_id) ?? callsInSub.value.get(call_id) ?? null
}

export const mainDelta = computed<DeltaBuffer | null>(() =>
  state.mainBranch ? (state.deltas[state.mainBranch] ?? null) : null,
)

export const isBusy = computed(() => !!state.mainBranch && !!state.busy[state.mainBranch])

export interface OwedReply {
  /** The recorded failure's message (empty when there is none) — then the
   * generic interruption text applies. */
  message: string
}

/** `branch`'s unanswered failure (`path` its nodes), shown as the error row at the end
 * of the conversation while the branch is idle. Read from the path, so it
 * survives a reload: a `turn.error` marker behind the head's last real node
 * (a user message or tool result still owed its reply). The same rule the
 * server's `branch.retry` accepts. An answered or re-prompted failure is
 * history and stays quiet; a hook-refused prompt records nothing (a toast). */
export function owedOf(branch: BranchId | null, path: Node[]): OwedReply | null {
  if (!branch || state.busy[branch]) return null
  let failure: OwedReply | null = null
  for (const n of [...path].reverse()) {
    if (n.body.type !== 'note') {
      const owes = n.body.type === 'user' || n.body.type === 'tool_result'
      return owes ? failure : null
    }
    const data = n.body.content.data
    if (!failure && data?.tag === TURN_ERROR_TAG) {
      failure = { message: (data.data as TurnError | null)?.message ?? '' }
    }
  }
  return null
}

/** Still-running tasks owned by `branch`, oldest first. */
export function runningOf(branch: BranchId | null): TaskInfo[] {
  if (!branch) return []
  return Object.values(state.tasks)
    .filter((t) => t.branch === branch && t.status === 'running')
    .sort((a, b) => a.started_at - b.started_at)
}

/** How many tasks the sub-agents of `root` (at any depth) are still
 *  running: no row shows them, but "stop all" takes them down too. */
export function nestedRunningOf(root: BranchId | null): number {
  if (!root) return 0
  const below = (id: BranchId): boolean => {
    for (let b = state.branches[id], guard = 0; b && guard++ < 1000;) {
      if (b.kind.type !== 'agent') return false
      if (b.kind.parent_branch === root) return true
      b = state.branches[b.kind.parent_branch]
    }
    return false
  }
  return Object.values(state.tasks).filter((t) => t.status === 'running' && below(t.branch)).length
}

export interface SiblingAlternative {
  /** Where the main line moves when it is picked: the newest end of its
   *  subtree. */
  node: NodeId
  /** The shown branch's head is inside this subtree. */
  current: boolean
}

/** Nodes of side questions asked off the main line (stored in `state.nodes`
 *  alongside it): not part of the main line, so never a variant of it.
 *  Sub-agents live in `state.subNodes` and never enter `state.nodes`. */
const offLine = computed<Set<NodeId>>(() => {
  const off = new Set<NodeId>()
  for (const id of state.mainSideBranches) {
    const b = state.branches[id]
    if (!b) continue
    let cur: NodeId | null | undefined = b.head
    let guard = 0
    while (cur && cur !== b.forked_from && state.nodes[cur] && guard++ < WALK_LIMIT) {
      off.add(cur)
      cur = state.nodes[cur].parent
    }
  }
  return off
})

/** Nodes in `state.nodes` with a main-line assistant node in their loaded
 *  subtree (themselves included): used to hide unreplied off-path variants
 *  (recalled or aborted prompts) from the 1/2 switcher and to tell a fresh
 *  unreplied prompt apart from a stopped regeneration. */
const repliedNodes = computed<Set<NodeId>>(() => {
  const out = new Set<NodeId>()
  for (const n of Object.values(state.nodes)) {
    if (n.body.type !== 'assistant' || offLine.value.has(n.id)) continue
    let cur: Node | undefined = n
    let guard = 0
    while (cur && !out.has(cur.id) && !offLine.value.has(cur.id) && guard++ < WALK_LIMIT) {
      out.add(cur.id)
      cur = cur.parent ? state.nodes[cur.parent] : undefined
    }
  }
  return out
})

/** Whether `id`'s main-line subtree produced an assistant reply — either
 *  loaded in `state.nodes` or summarized by the server in `variantEnds`
 *  (the server omits unreplied off-path variants from `variantEnds`). */
function hasReply(id: NodeId): boolean {
  return repliedNodes.value.has(id) || id in state.variantEnds
}

/** The latest user message on the loaded main line, if any. */
export const lastUserNode = computed<Node | null>(() => {
  const path = pathNodes.value
  for (let i = path.length - 1; i >= 0; i--) {
    if (path[i]!.body.type === 'user') return path[i]!
  }
  return null
})

/** The latest user message on the live main line when the model has not
 *  written an assistant reply for it yet and it has no earlier reply variant
 *  (not a regeneration of an already-answered prompt). */
export const unrepliedPrompt = computed<Node | null>(() => {
  if (!state.mainBranch || state.lineEnd) return null
  const path = pathNodes.value
  for (let i = path.length - 1; i >= 0; i--) {
    const n = path[i]!
    if (n.body.type === 'note') continue
    if (n.body.type !== 'user' || !n.parent) return null
    if (repliedNodes.value.has(n.id)) return null
    for (const id of Object.keys(state.variantEnds)) {
      if (state.nodes[id]?.parent === n.id) return null
    }
    return n
  }
  return null
})

/** Main-line variant index and `loneNote` set, built together in one pass:
 *  non-current off-path subtrees that never got an assistant reply are
 *  omitted from both so recalled/aborted prompts leave no dead 1/2 switcher
 *  and do not block `forkPoint`. */
const variantLayout = computed<{ index: Map<NodeId, SiblingAlternative[]>; lone: Set<NodeId> }>(() => {
  const children = new Map<NodeId, Node[]>()
  for (const n of Object.values(state.nodes)) {
    if (!n.parent || offLine.value.has(n.id)) continue
    const list = children.get(n.parent) ?? []
    list.push(n)
    children.set(n.parent, list)
  }
  // The newest leaf under each node.
  const newest = new Map<NodeId, Node>()
  for (const leaf of Object.values(state.nodes)) {
    if (children.has(leaf.id) || offLine.value.has(leaf.id)) continue
    let cur: Node | undefined = leaf
    let guard = 0
    while (cur && guard++ < WALK_LIMIT) {
      const best = newest.get(cur.id)
      if (best && best.at >= leaf.at) break
      newest.set(cur.id, leaf)
      cur = cur.parent ? state.nodes[cur.parent] : undefined
    }
  }
  // The child of each ancestor the shown head descends through.
  const shownChildOf = new Map<NodeId, NodeId>()
  let cur: NodeId | null | undefined = currentBranch.value?.head
  let prev: NodeId | null = null
  let guard = 0
  while (cur && state.nodes[cur] && guard++ < WALK_LIMIT) {
    if (prev) shownChildOf.set(cur, prev)
    prev = cur
    cur = state.nodes[cur].parent
  }
  // A variant the tree sent only the first node of ends where the server
  // said; one loaded further (a line the head left here) where it does now.
  const endOf = (id: NodeId): NodeId => {
    const local = newest.get(id)?.id
    return local && local !== id ? local : (state.variantEnds[id] ?? id)
  }
  const head = currentBranch.value?.head ?? null
  const index = new Map<NodeId, SiblingAlternative[]>()
  const lone = new Set<NodeId>()
  for (const [parentId, kids] of children) {
    const shown = shownChildOf.get(parentId) ?? null
    const visible = kids.filter((n) => n.id === shown || hasReply(n.id))
    const parent = state.nodes[parentId]
    if (parent?.body.type === 'note' && visible.length === 1 && !offLine.value.has(parentId)) {
      lone.add(parentId)
    }
    // Head stopped right on a node that already has replied children (e.g. a
    // regenerated reply cancelled before appending anything): treat the empty
    // continuation at head as the current alternative beside them.
    const atHead = parentId === head
    if (visible.length + (atHead ? 1 : 0) < 2) continue
    const list: SiblingAlternative[] = visible
      .sort((a, b) => a.at - b.at || a.id.localeCompare(b.id))
      .map((n) => ({ node: endOf(n.id), current: n.id === shown }))
    if (atHead) list.push({ node: parentId, current: true })
    index.set(parentId, list)
  }
  return { index, lone }
})

/**
 * Where the variants of a message under `parentId` part: `parentId`, or,
 * while only notes hang between (a model marker an edited message was sent
 * under), the ancestor with several children. The message sent after an
 * edit forks where the message it replaces does, not under the marker.
 */
export function forkPoint(parentId: NodeId | null): NodeId | null {
  let cur = parentId
  let guard = 0
  while (cur && guard++ < WALK_LIMIT) {
    const n: Node | undefined = state.nodes[cur]
    if (!n?.parent || n.body.type !== 'note' || !variantLayout.value.lone.has(cur)) break
    cur = n.parent
  }
  return cur
}

/**
 * The alternatives at a message: one per replied (or current) child subtree
 * of its [`forkPoint`](parentId) on the main line. What sub-agents (a
 * `mode: "fork"` child at an assistant node) and side questions added is
 * not one.
 */
export function siblingAlternatives(parentId: NodeId | null): SiblingAlternative[] {
  const fork = forkPoint(parentId)
  return (fork && variantLayout.value.index.get(fork)) || []
}
