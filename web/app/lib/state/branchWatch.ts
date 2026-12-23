// Branch content watch (`branch.watch { ids }`): tell the server which
// branches this client is showing, so unwatched sub-agents' streaming
// deltas, tool progress and appended nodes stay off the wire.
//
// Like `useTaskWatch`, views register the branches they show and the union
// is sent on the socket; newly watched running branches come back with
// their streamed snapshot (`live`), merged seamlessly with pushes in flight.

import { onScopeDispose, watch } from 'vue'
import { rumu } from '../api'
import type { BranchId, LiveTurn } from '../types'
import { state } from './state'
import { applyLiveSnapshot } from './stream'

/** How many views watch each branch. */
const wanted = new Map<BranchId, number>()
/** The set last sent on this connection, sorted and joined; `null` before
 *  the first (until then the server sends every branch's pushes). */
let sent: string | null = null
let scheduled = false

function schedule(): void {
  if (scheduled) return
  scheduled = true
  queueMicrotask(() => {
    scheduled = false
    void sync()
  })
}

async function sync(): Promise<void> {
  const ids = [...wanted.keys()].sort()
  const key = ids.join('\n')
  if (key === sent) return
  const prev = new Set(sent ? sent.split('\n').filter(Boolean) : [])
  sent = key
  // Drop stale live buffers of branches no longer watched: they stop
  // receiving deltas and tool progress, and will re-sync on re-open.
  for (const id of prev) {
    if (wanted.has(id)) continue
    delete state.deltas[id]
    delete state.retrying[id]
    const prefix = `${id}:`
    for (const k of Object.keys(state.toolProgress)) {
      if (k.startsWith(prefix)) delete state.toolProgress[k]
    }
    // An unwatched sub-agent or side branch will miss nodes while closed;
    // mark it so re-opening fetches its up-to-date path.
    const kind = state.branches[id]?.kind.type
    if (kind === 'agent' || kind === 'side') delete state.agentNodes[id]
  }
  try {
    const r = await rumu.request<{ live?: Record<BranchId, LiveTurn> }>('branch.watch', { ids })
    if (!r?.live) return
    for (const [id, live] of Object.entries(r.live)) {
      if (!wanted.has(id)) continue
      applyLiveSnapshot(id, live)
    }
  } catch {
    // Not connected (or an older server without `branch.watch`): on
    // reconnect `resyncBranchWatch` sends the set again.
    sent = null
  }
}

/** Tell the server right away to watch `ids` (and sync the wanted set when
 *  `flush` runs). Called before `session.tree` so pushes join the tree
 *  snapshot without a gap, and on `closeSession` to drop the watch
 *  immediately. */
export function watchBranchesNow(ids: BranchId[], includeWanted = true): void {
  const merged = new Set<BranchId>(includeWanted ? wanted.keys() : [])
  for (const id of ids) if (id) merged.add(id)
  const sorted = [...merged].sort()
  sent = sorted.join('\n')
  rumu.request('branch.watch', { ids: sorted }).catch(() => {})
}

/** Flush any pending `branch.watch` immediately so a following `branch.nodes`
 *  snapshot cannot miss pushes between the watch and the fetch. */
export async function flushBranchWatch(): Promise<void> {
  if (scheduled) {
    scheduled = false
    await sync()
  }
}

/** A new connection watches nothing yet: send the current set again. */
export function resyncBranchWatch(): void {
  sent = null
  schedule()
}

function hold(id: BranchId): void {
  wanted.set(id, (wanted.get(id) ?? 0) + 1)
}

function release(id: BranchId): void {
  const n = (wanted.get(id) ?? 0) - 1
  if (n > 0) wanted.set(id, n)
  else wanted.delete(id)
}

/** Watch the branches `ids` names while the calling scope lives. */
export function useBranchWatch(ids: () => (BranchId | null | undefined)[]): void {
  let held: BranchId[] = []
  watch(
    () => {
      const seen = new Set<BranchId>()
      const out: BranchId[] = []
      for (const id of ids()) {
        if (id && !seen.has(id)) {
          seen.add(id)
          out.push(id)
        }
      }
      out.sort()
      return out.join('\n')
    },
    (key) => {
      const next = key ? key.split('\n') : []
      next.forEach(hold)
      held.forEach(release)
      held = next
      schedule()
    },
    { immediate: true },
  )
  onScopeDispose(() => {
    held.forEach(release)
    held = []
    schedule()
  })
}
