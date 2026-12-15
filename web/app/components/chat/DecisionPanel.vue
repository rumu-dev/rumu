<script setup lang="ts">
// A tool call waiting on the user (`decision.requested`): questions an `ask`
// puts to the user (QuestionsForm), or approval of an `ask` between
// assistants, mounting a deck, writing to another deck, a link into
// another deck, or creating or changing a deck or a workspace. It
// unfolds from the top of the composer, so the request sits where the reply
// to it would be written; the oldest pending one of the open session shows,
// the rest wait their turn (other sessions' requests are marked in the
// sidebar). Escape declines (or dismisses the questions), unless focus is in
// a text field.
//
// It never grows past the room the sheet has: the sheet hands it whatever
// height is left above the writing, and the panel caps and scrolls within
// that — so a long request on a phone no longer pushes the writing and its
// send key off the sheet's bottom edge.
//
// The title row folds the panel down to itself: the request stays pending
// (and answers already typed stay put), while the conversation above gets
// the room back. A request that arrives afterwards unfolds it again.
//
// A request with a clock shows how long until it is withdrawn, and the first
// real touch of the panel stops the clock for good: reading the request is
// not the same as leaving it, so folding the panel down, scrolling it or
// typing in it all keep it waiting (Escape answers it, so it does not).
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from 'vue'
import { t } from '../../i18n'
import { catOf } from '../../lib/assistantFace'
import { answerDecision, holdDecision, state } from '../../lib/store'
import type { DecisionScope, FilePatch, PendingDecision } from '../../lib/types'
import { splitLines } from '../../lib/diff'
import RumuCat from '../brand/RumuCat.vue'
import Icon from '../ui/Icon.vue'
import Popover from '../ui/Popover.vue'
import FileDiff from './FileDiff.vue'
import QuestionsForm from './QuestionsForm.vue'

const pending = computed(() => state.decisions.filter((d) => d.session === state.sessionId))
const cat = computed(() => (state.session ? catOf(state.assistants, state.session.assistant) : undefined))
const current = computed(() => pending.value[0] ?? null)

/** What the panel shows: the current request, or the last one while the
 *  panel folds away after it was answered. */
const shown = shallowRef<PendingDecision | null>(current.value)
/** Folded down to the title row. */
const folded = ref(false)
watch(current, (d, prev) => {
  if (d) {
    shown.value = d
    // A hold replaces the request object; that is no new request.
    if (d.id !== prev?.id) folded.value = false
  }
})

/** Ticks while the current request has a clock. */
const now = ref(Date.now())
let clock: ReturnType<typeof setInterval> | undefined
watch(
  () => current.value?.expires_at,
  (at) => {
    clearInterval(clock)
    now.value = Date.now()
    clock = at === undefined ? undefined : setInterval(() => (now.value = Date.now()), 1000)
  },
  { immediate: true },
)
onBeforeUnmount(() => clearInterval(clock))

/** "Skips in …" for the shown request, while its clock runs. */
const countdown = computed(() => {
  const at = shown.value?.expires_at
  if (at === undefined) return null
  const secs = Math.max(0, Math.ceil((at - now.value) / 1000))
  return secs >= 60
    ? t('chat.ask.expiresMin', { n: Math.floor(secs / 60) })
    : t('chat.ask.expiresSec', { n: secs })
})

/** Title, quoted detail (if any) and hint for the shown request. */
interface RequestView {
  title: string
  detail: string | null
  hint: string | null
  /** A workspace entry change, shown side by side. */
  before?: string
  after?: string
  /** The card the request is about (`from → to` for a move), heading its
   *  rows: card panels carry no hint unless the rows cannot tell it. */
  where?: string
  /** A card shown as diff rows: what a write changes, a new card all added
   *  (`args.content`, no patch), a removed one all removed. */
  diff?: { patch: FilePatch | null; args: Record<string, unknown> | null; path: string }
  /** What "allow for this session" / "always allow" would cover, shown
   *  on hovering those buttons. */
  scope?: { session: string; always: string }
}

/** What a lasting answer covers, by the kind of action asked about. A grant
 *  is per action and per target, never per request: one write grant covers
 *  writing, deleting and moving any card of the deck, one create grant any
 *  new deck. Requests that change grants are once-only and show none. */
type GrantAction = 'write' | 'ask' | 'mount' | 'link' | 'configure' | 'create' | 'workspace'
function scopeOf(action: GrantAction, vars: Record<string, string>): RequestView['scope'] {
  return {
    session: t(`chat.ask.scope.${action}.session`, vars),
    always: t(`chat.ask.scope.${action}.always`, vars),
  }
}

/** A card's view as all-removed rows: what leaves a deck. */
function removedPatch(text: string): FilePatch {
  const lines = splitLines(text)
  return {
    kind: 'delete',
    hunks: lines.length
      ? [
          {
            old_start: 1,
            old_lines: lines.length,
            new_start: 0,
            new_lines: 0,
            lines: lines.map((l) => `-${l}`),
          },
        ]
      : [],
  }
}

/** The (?) beside the answers is open: Escape is its to close, not a
 *  decline of the request. */
const helpOpen = ref(false)

/** The (?)'s rows: each answer and what it lets through for this request. */
const scopeRows = computed(() => {
  const s = view.value?.scope
  if (!s) return []
  return [
    { label: t('chat.ask.once'), text: t('chat.ask.scopeOnce') },
    { label: t('chat.ask.session'), text: s.session },
    { label: t('chat.ask.always'), text: s.always },
  ]
})

const view = computed<RequestView | null>(() => {
  const r = shown.value?.request
  if (!r) return null
  switch (r.kind) {
    case 'questions':
      return { title: t('chat.ask.questionsTitle', { from: r.from }), detail: null, hint: null }
    case 'ask':
      return {
        title: t('chat.ask.title', { from: r.from, to: r.to }),
        detail: r.task,
        hint: t('chat.ask.hint', { from: r.from, to: r.to }),
        scope: scopeOf('ask', { from: r.from, to: r.to }),
      }
    case 'deck_mount':
      if (r.project)
        return {
          title: t('chat.ask.moveProjectTitle', { from: r.from, project: r.deck }),
          detail: null,
          hint: t('chat.ask.moveProjectHint', { at: r.at }),
          scope: scopeOf('mount', { from: r.from, deck: r.deck }),
        }
      return {
        title: t('chat.ask.mountTitle', { from: r.from, deck: r.deck }),
        detail: null,
        hint: t('chat.ask.mountHint', { deck: r.deck, at: r.at }),
        scope: scopeOf('mount', { from: r.from, deck: r.deck }),
      }
    case 'card_write': {
      // A new card is all additions, so it shows whole; changing or moving
      // one shows the lines that change (a move's source is the old side).
      // An update too large to diff comes without hunks: it shows whole too.
      // The rows say what changes, under the card's path; a hint is left
      // only where they cannot: nothing changes, or no rows (too long).
      const patch = r.patch ?? null
      const hunks = patch?.hunks ?? null
      const same = !!hunks && !hunks.length
      const src = r.move_from ?? null
      const into = src !== null && src.deck_id !== r.deck_id
      const vars = { from: r.from, deck: r.deck }
      const title = into
        ? t('chat.ask.moveInTitle', vars)
        : src
          ? t('chat.ask.moveTitle', vars)
          : patch
            ? t('chat.ask.writeTitle', vars)
            : t('chat.ask.writeNewTitle', vars)
      return {
        title,
        where: src ? `${src.path} → ${r.path}` : r.path,
        // A new card renders as all-added rows, from its content.
        detail: hunks || !patch ? null : r.content,
        hint: same ? t('chat.ask.sameHint') : patch && !hunks ? t('chat.ask.wholeHint') : null,
        diff: !patch
          ? { patch: null, args: { content: r.content }, path: r.path }
          : hunks?.length
            ? { patch, args: null, path: r.path }
            : undefined,
        scope: scopeOf('write', { from: r.from, deck: r.deck }),
      }
    }
    case 'card_link':
      return {
        title: t('chat.ask.linkTitle', { from: r.from, to: r.to }),
        detail: `${r.path} → ${r.target}`,
        hint: t('chat.ask.linkHint', { path: r.path, target: r.target }),
        scope: scopeOf('link', { from: r.from, to: r.to }),
      }
    case 'card_delete': {
      // Leaving this deck in a move is a delete as far as it goes, but the
      // card lives on at the other end.
      const to = r.moved_to ?? null
      const vars = { from: r.from, deck: r.deck }
      return {
        title: to ? t('chat.ask.moveOutTitle', vars) : t('chat.ask.deleteTitle', vars),
        where: to ? `${r.path} → ${to.path}` : r.path,
        detail: null,
        hint: null,
        // Gone from this deck either way: all removed rows.
        diff: { patch: removedPatch(r.content), args: null, path: r.path },
        scope: scopeOf('write', { from: r.from, deck: r.deck }),
      }
    }
    case 'deck_create':
      return {
        title: t(`chat.ask.deckCreateTitle.${r.deck_kind}`, { from: r.from, name: r.name }),
        detail: r.content,
        hint: r.once ? t('chat.ask.grantsHint') : null,
        scope: scopeOf('create', { from: r.from }),
      }
    case 'deck_change':
      return {
        title: t('chat.ask.deckChangeTitle', { from: r.from, deck: r.deck }),
        detail: null,
        hint: r.once ? t('chat.ask.grantsHint') : null,
        before: r.before,
        after: r.after,
        scope: scopeOf('configure', { from: r.from, deck: r.deck }),
      }
    case 'workspace_change':
      return {
        title: t('chat.ask.workspaceChangeTitle', { from: r.from, name: r.name }),
        detail: null,
        hint: null,
        before: r.before,
        after: r.after,
        scope: scopeOf('workspace', { from: r.from, name: r.name }),
      }
    case 'workspace_delete':
      return {
        title: t('chat.ask.workspaceDeleteTitle', { from: r.from, name: r.name }),
        detail: r.before,
        hint: t('chat.ask.workspaceDeleteHint'),
        scope: scopeOf('workspace', { from: r.from, name: r.name }),
      }
  }
})

function answer(allow: boolean, scope: DecisionScope = 'once'): void {
  if (current.value) void answerDecision(current.value.id, { allow, scope })
}

/** Any interaction with the panel stops the shown request's clock: touching
 *  it at all — scrolling the detail, typing an answer, or just folding the
 *  panel down to its title — means the user is on it, so it waits for them
 *  rather than being withdrawn. Escape answers it instead, so not that key. */
function hold(e: Event): void {
  if (e instanceof KeyboardEvent && e.key === 'Escape') return
  const d = current.value
  if (d) holdDecision(d.id)
}

/** A request no lasting answer may cover (a change to a deck's grants):
 *  only "allow once" is offered. */
const onceOnly = computed(() => {
  const r = shown.value?.request
  return !!r && 'once' in r && r.once === true
})

/** Decline the current request, or dismiss its questions. */
function decline(): void {
  const d = current.value
  if (d) void answerDecision(d.id, d.request.kind === 'questions' ? {} : { allow: false })
}

// Capture phase, before the panels and drawers below it hear the key.
function onKey(e: KeyboardEvent): void {
  const el = document.activeElement
  const typing =
    el instanceof HTMLInputElement ||
    el instanceof HTMLTextAreaElement ||
    (el as HTMLElement | null)?.isContentEditable
  if (e.key === 'Escape' && current.value && !typing && !helpOpen.value) {
    e.stopPropagation()
    decline()
  }
}

onMounted(() => window.addEventListener('keydown', onKey, true))
onBeforeUnmount(() => window.removeEventListener('keydown', onKey, true))
</script>

<template>
  <!-- 0fr ↔ 1fr rows: the sheet grows upward by exactly the panel's height -->
  <div
    class="grid cursor-auto overflow-hidden rounded-t-[inherit] transition-[grid-template-rows] duration-300 ease-soft"
    :class="current ? 'grid-rows-[1fr]' : 'grid-rows-[0fr]'"
    :inert="!current"
    @pointerdown.capture="hold"
    @keydown.capture="hold"
    @wheel.capture="hold"
  >
    <!-- min-w-0: the folded title is one nowrap line, and without it the row
         sizes the panel to that line instead of the sheet's width -->
    <div class="min-h-0 min-w-0">
      <Transition
        mode="out-in"
        enter-active-class="transition duration-200 ease-soft"
        enter-from-class="translate-y-1 opacity-0"
        leave-active-class="transition duration-100"
        leave-to-class="opacity-0"
      >
        <div
          v-if="shown && view"
          :key="shown.id"
          class="flex h-full max-h-[min(70dvh,560px)] flex-col border-b border-line-soft bg-surface-2/50 px-4 pt-3 pb-3"
          role="alertdialog"
          aria-modal="false"
          :aria-label="view.title"
        >
          <button
            type="button"
            class="flex w-full flex-none items-center gap-2 text-left"
            :aria-expanded="!folded"
            :aria-label="folded ? t('chat.ask.unfold') : t('chat.ask.fold')"
            @click="folded = !folded"
          >
            <RumuCat state="waiting" :cat="cat" :size="34" :paper="false" class="-my-1 flex-none" />
            <span class="min-w-0 flex-1 text-message font-semibold text-ink" :class="{ truncate: folded }">
              {{ view.title }}
            </span>
            <span v-if="countdown" class="flex-none text-micro text-ink-3 tabular-nums">
              {{ countdown }}
            </span>
            <span v-if="pending.length > 1" class="flex-none text-micro text-ink-3 tabular-nums">
              1 / {{ pending.length }}
            </span>
            <Icon
              name="chevron"
              :size="14"
              class="flex-none text-ink-3 transition-transform duration-200"
              :class="folded ? '-rotate-90' : 'rotate-90'"
            />
          </button>
          <div
            class="grid min-h-0 overflow-hidden transition-[grid-template-rows] duration-300 ease-soft"
            :class="folded ? 'grid-rows-[0fr]' : 'grid-rows-[1fr]'"
            :inert="folded"
          >
            <div class="flex min-h-0 flex-col">
              <QuestionsForm
                v-if="shown.request.kind === 'questions'"
                :id="shown.id"
                :request="shown.request"
              />
              <div v-else class="min-h-0 flex-1 overflow-y-auto">
                <div v-if="view.before !== undefined" class="mt-2 grid gap-2 sm:grid-cols-2">
                  <div>
                    <p class="text-micro text-ink-3">{{ t('chat.ask.before') }}</p>
                    <blockquote
                      class="mt-1 max-h-40 overflow-y-auto rounded-control bg-surface px-3 py-2 font-mono text-micro whitespace-pre-wrap text-ink-2 ring-1 ring-line-soft"
                    >
                      {{ view.before }}
                    </blockquote>
                  </div>
                  <div>
                    <p class="text-micro text-ink-3">{{ t('chat.ask.after') }}</p>
                    <blockquote
                      class="mt-1 max-h-40 overflow-y-auto rounded-control bg-surface px-3 py-2 font-mono text-micro whitespace-pre-wrap text-ink-2 ring-1 ring-line-soft"
                    >
                      {{ view.after }}
                    </blockquote>
                  </div>
                </div>
                <div
                  v-else-if="view.diff"
                  class="card-diff mt-2 overflow-hidden rounded-control ring-1 ring-line-soft"
                >
                  <p
                    v-if="view.where"
                    class="truncate border-b border-line-soft bg-surface-2 px-3 py-1 font-mono text-micro text-ink-3"
                    :title="view.where"
                  >
                    {{ view.where }}
                  </p>
                  <FileDiff
                    :patch="view.diff.patch"
                    :path="view.diff.path"
                    :args="view.diff.args"
                    lang="markdown"
                  />
                </div>
                <template v-else>
                  <p
                    v-if="view.where"
                    class="mt-2 truncate font-mono text-micro text-ink-2"
                    :title="view.where"
                  >
                    {{ view.where }}
                  </p>
                  <blockquote
                    v-if="view.detail"
                    class="mt-2 max-h-40 overflow-y-auto rounded-control bg-surface px-3 py-2 text-secondary whitespace-pre-wrap text-ink-2 ring-1 ring-line-soft"
                  >
                    {{ view.detail }}
                  </blockquote>
                </template>
                <p v-if="view.hint" class="mt-1.5 text-micro text-ink-3">{{ view.hint }}</p>
                <div class="mt-2.5 flex flex-wrap items-center justify-end gap-1.5">
                  <button
                    type="button"
                    class="btn flex-auto px-3 py-1 sm:mr-auto sm:flex-none"
                    @click="answer(false)"
                  >
                    {{ t('chat.ask.deny') }}
                  </button>
                  <Popover
                    v-if="!onceOnly && view.scope"
                    :label="t('chat.ask.scopeTitle')"
                    placement="top-end"
                    @update:open="helpOpen = $event"
                  >
                    <template #trigger="{ open, toggle }">
                      <button
                        type="button"
                        class="inline-flex size-7 flex-none items-center justify-center rounded-full leading-0 text-ink-3 transition-colors hover:bg-surface-2 hover:text-ink"
                        :class="{ 'bg-surface-2 text-ink': open }"
                        :aria-label="t('chat.ask.scopeTitle')"
                        :aria-expanded="open"
                        @click="toggle"
                      >
                        <Icon name="help" :size="16" />
                      </button>
                    </template>
                    <dl class="space-y-2 text-secondary">
                      <div v-for="row in scopeRows" :key="row.label">
                        <dt class="font-semibold text-ink">{{ row.label }}</dt>
                        <dd class="text-ink-2">{{ row.text }}</dd>
                      </div>
                    </dl>
                  </Popover>
                  <button
                    v-if="!onceOnly"
                    type="button"
                    class="btn flex-auto px-3 py-1 sm:flex-none"
                    @click="answer(true, 'always')"
                  >
                    {{ t('chat.ask.always') }}
                  </button>
                  <button
                    v-if="!onceOnly"
                    type="button"
                    class="btn flex-auto px-3 py-1 sm:flex-none"
                    @click="answer(true, 'session')"
                  >
                    {{ t('chat.ask.session') }}
                  </button>
                  <button
                    type="button"
                    class="btn btn-primary flex-auto px-3 py-1 sm:flex-none"
                    @click="answer(true)"
                  >
                    {{ t('chat.ask.once') }}
                  </button>
                </div>
              </div>
            </div>
          </div>
        </div>
      </Transition>
    </div>
  </div>
</template>

<style scoped>
/* The card's diff takes the place of the quoted detail, in a box of its own:
 * it is the request's content, so it gets the room the panel has left above
 * the writing, not FileDiff's full tool-row height. */
.card-diff :deep(.fdiff) {
  max-height: 260px;
  border-top: none;
}
</style>
