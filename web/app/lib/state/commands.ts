// The slash commands the composer knows: its own (`/compact`, `/btw`,
// `/goal`, `/plan`, `/model`, run in Composer.submit) and the ones plugins
// registered (lib/plugins). They need a plain draft: no edit, no
// attachments; `/goal` and `/plan` also need a session.
import { computed, type Ref } from 'vue'
import { t } from '../../i18n'
import { plugins } from '../plugins'
import { models } from './models'
import { state } from './state'

export interface Command {
  name: string
  /** What it does, in a few words. */
  label: string
  /** What may follow the name. */
  arg?: string
  icon: string
  tone?: 'brand' | 'agent'
}

/** The commands a composer offers; none while `off`. */
export function useCommands(off: Ref<boolean>) {
  const all = computed<Command[]>(() => {
    if (off.value) return []
    const own: Command[] = [
      ...(state.sessionId
        ? [
            {
              name: 'compact',
              label: t('chat.command.compact'),
              arg: t('chat.command.compactArg'),
              icon: 'history',
              tone: 'brand' as const,
            },
            {
              name: 'btw',
              label: t('chat.side.title'),
              arg: t('chat.command.btwArg'),
              icon: 'side',
              tone: 'agent' as const,
            },
            {
              name: 'goal',
              label: t('chat.command.goal'),
              arg: t('chat.command.goalArg'),
              icon: 'pin',
              tone: 'brand' as const,
            },
            {
              name: 'plan',
              label: t('chat.command.plan'),
              arg: t('chat.command.planArg'),
              icon: 'note',
              tone: 'agent' as const,
            },
          ]
        : []),
      ...(models.settings
        ? [
            {
              name: 'model',
              label: t('chat.command.model'),
              icon: 'model',
            },
          ]
        : []),
    ]
    const taken = new Set(own.map((c) => c.name))
    return [
      ...own,
      ...plugins.commands
        .filter((c) => !taken.has(c.name))
        .map((c) => ({ name: c.name, label: c.description ?? c.plugin, arg: c.arg, icon: 'plugin' })),
    ]
  })

  /** The commands whose name starts with `query`. */
  function matching(query: string): Command[] {
    return all.value.filter((c) => c.name.startsWith(query))
  }

  /** The known command `text` opens with (`/name`, then a space or the end). */
  function leading(text: string): Command | null {
    const m = /^\/([\w-]+)(?=\s|$)/.exec(text)
    return (m && all.value.find((c) => c.name === m[1])) || null
  }

  return { matching, leading }
}
