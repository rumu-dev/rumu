// The composer's last pick, remembered in this browser so a new session
// starts where the previous one left off: the model, the project last in
// view, the assistant last used in each project; which sessions the sidebar
// lists, with the groups left collapsed; how much of a conversation the
// timeline rail holds.

import { reactive, watch } from 'vue'
import type { ModelUse } from '../generated/ModelUse'

const KEY = 'rumu.composer'

interface Prefs {
  model: ModelUse | null
  /** Collapsed sidebar groups, by group key (a project or assistant id). */
  collapsedProjects: Record<string, boolean>
  /** What the sidebar lists: every session by project, or only those that
   *  need the user. */
  sidebarView: 'all' | 'inbox'
  /** The most views of conversation the timeline rail holds before it
   *  shows a sliding window instead (ctrl + wheel over the rail). */
  railScreens: number
}

function load(): Partial<Prefs> {
  try {
    const stored = JSON.parse(localStorage.getItem(KEY) ?? '{}') as Partial<Prefs> & {
      lastProject?: unknown
      lastProjects?: unknown
      assistantByProject?: unknown
      sidebarGrouping?: unknown
      attentionFirst?: unknown
    }
    const {
      lastProject: _lp,
      lastProjects: _lps,
      assistantByProject: _abp,
      sidebarGrouping: _grouping,
      attentionFirst: _first,
      ...rest
    } = stored
    return rest
  } catch {
    return {}
  }
}

export const prefs = reactive<Prefs>({
  model: null,
  collapsedProjects: {},
  sidebarView: 'all',
  railScreens: 100,
  ...load(),
})

watch(prefs, (p) => localStorage.setItem(KEY, JSON.stringify(p)), { deep: true })
