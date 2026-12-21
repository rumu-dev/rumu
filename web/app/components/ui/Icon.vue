<script setup lang="ts">
// Material Design Icons, addressed by the app's own semantic names.
//
// The svg sits on the baseline of an inline-block that inherits the surrounding font and line
// height, so beside text it centres on that font's cap height under any flex alignment, with no
// per-site nudging. Icon-only containers set `line-height: 0` to centre it on its own box.
import {
  mdiAccountOutline,
  mdiApplicationOutline,
  mdiArrowCollapseUp,
  mdiArrowLeft,
  mdiArrowRight,
  mdiArrowTopRight,
  mdiArrowUp,
  mdiBellOutline,
  mdiCancel,
  mdiCardsOutline,
  mdiChartBoxOutline,
  mdiCheck,
  mdiChevronDown,
  mdiChevronUp,
  mdiChevronRight,
  mdiClose,
  mdiCloseCircleOutline,
  mdiCodeTags,
  mdiCogOutline,
  mdiCommentQuestionOutline,
  mdiCreationOutline,
  mdiDice5Outline,
  mdiCompassOutline,
  mdiConsole,
  mdiContentCopy,
  mdiDotsHorizontal,
  mdiDownload,
  mdiEmailMarkAsUnread,
  mdiEyeOutline,
  mdiFileDocumentOutline,
  mdiFileOutline,
  mdiFilePlusOutline,
  mdiFolderOutline,
  mdiFormatListBulleted,
  mdiFormatQuoteOpen,
  mdiHelpCircleOutline,
  mdiHistory,
  mdiHomeOutline,
  mdiImageOutline,
  mdiLayersOutline,
  mdiLightbulbOutline,
  mdiLinkVariant,
  mdiMagnify,
  mdiMenu,
  mdiMessageTextOutline,
  mdiMinus,
  mdiMusicNoteOutline,
  mdiNoteTextOutline,
  mdiPaletteOutline,
  mdiPaperclip,
  mdiPencilOutline,
  mdiPinOutline,
  mdiPlus,
  mdiPowerPlugOutline,
  mdiServerOutline,
  mdiProgressClock,
  mdiPuzzleOutline,
  mdiRefresh,
  mdiSourceBranch,
  mdiSourceFork,
  mdiStop,
  mdiStopCircleOutline,
  mdiSubdirectoryArrowLeft,
  mdiSubdirectoryArrowRight,
  mdiSwapHorizontal,
  mdiTimelineTextOutline,
  mdiTimerOutline,
  mdiTrashCanOutline,
  mdiTuneVariant,
  mdiUndoVariant,
  mdiVideoOutline,
  mdiWrenchOutline,
} from '@mdi/js'

defineOptions({ inheritAttrs: false })

const props = withDefaults(defineProps<{ name: string; size?: number }>(), { size: 14 })

const paths: Record<string, string> = {
  user: mdiAccountOutline,
  memory: mdiLayersOutline,
  pin: mdiPinOutline,
  link: mdiLinkVariant,
  mount: mdiFolderOutline,
  tool: mdiWrenchOutline,
  read: mdiEyeOutline,
  write: mdiFilePlusOutline,
  list: mdiFormatListBulleted,
  bash: mdiConsole,
  deck: mdiCardsOutline,
  switch: mdiSwapHorizontal,
  palette: mdiPaletteOutline,
  bell: mdiBellOutline,
  ask: mdiCommentQuestionOutline,
  mcp: mdiPuzzleOutline,
  plugin: mdiPowerPlugOutline,
  machine: mdiServerOutline,
  regenerate: mdiRefresh,
  copy: mdiContentCopy,
  edit: mdiPencilOutline,
  trash: mdiTrashCanOutline,
  agent: mdiCompassOutline,
  fork: mdiSourceFork,
  branches: mdiSourceBranch,
  side: mdiSubdirectoryArrowRight,
  unside: mdiSubdirectoryArrowLeft,
  quote: mdiFormatQuoteOpen,
  blocked: mdiCancel,
  error: mdiCloseCircleOutline,
  ok: mdiCheck,
  unread: mdiEmailMarkAsUnread,
  note: mdiNoteTextOutline,
  history: mdiHistory,
  undo: mdiUndoVariant,
  file: mdiFileOutline,
  external: mdiArrowTopRight,
  close: mdiClose,
  menu: mdiMenu,
  more: mdiDotsHorizontal,
  chevron: mdiChevronRight,
  down: mdiChevronDown,
  'chev-up': mdiChevronUp,
  'fold-up': mdiArrowCollapseUp,
  stats: mdiChartBoxOutline,
  view: mdiTuneVariant,
  search: mdiMagnify,
  plus: mdiPlus,
  minus: mdiMinus,
  send: mdiArrowUp,
  up: mdiArrowUp,
  back: mdiArrowLeft,
  forward: mdiArrowRight,
  home: mdiHomeOutline,
  image: mdiImageOutline,
  attach: mdiPaperclip,
  audio: mdiMusicNoteOutline,
  video: mdiVideoOutline,
  document: mdiFileDocumentOutline,
  stop: mdiStop,
  brain: mdiLightbulbOutline,
  model: mdiCreationOutline,
  settings: mdiCogOutline,
  chat: mdiMessageTextOutline,
  trace: mdiTimelineTextOutline,
  artifact: mdiApplicationOutline,
  code: mdiCodeTags,
  download: mdiDownload,
  dice: mdiDice5Outline,
  running: mdiProgressClock,
  cancelled: mdiStopCircleOutline,
  lost: mdiHelpCircleOutline,
  help: mdiHelpCircleOutline,
  timer: mdiTimerOutline,
}
</script>

<template>
  <span class="icon">
    <svg
      v-bind="$attrs"
      :width="size"
      :height="size"
      viewBox="0 0 24 24"
      fill="currentColor"
      aria-hidden="true"
      :style="{ verticalAlign: `calc((1cap - ${size}px) / 2)` }"
    >
      <template v-if="props.name === 'cat'">
        <path
          d="M 3.4 14.2 C 3.4 10.4 4.1 6.8 5.5 4.9 C 6.2 4.0 7.5 4.4 9.0 6.5 Q 12 6.0 15.0 6.5 C 16.5 4.4 17.8 4.0 18.5 4.9 C 19.9 6.8 20.6 10.4 20.6 14.2 C 20.6 18.4 18.2 19.8 12.0 19.8 C 5.8 19.8 3.4 18.4 3.4 14.2 Z"
          fill="none"
          stroke="currentColor"
          stroke-width="1.9"
          stroke-linejoin="round"
        />
        <rect x="8.3" y="11.4" width="1.9" height="3.4" rx="0.95" />
        <rect x="13.8" y="11.4" width="1.9" height="3.4" rx="0.95" />
      </template>
      <path v-else :d="paths[props.name] ?? paths.note" />
    </svg>
  </span>
</template>

<style scoped>
.icon {
  display: inline-block;
  flex: none;
}

.icon > svg {
  display: inline; /* preflight makes svg block, which ignores vertical-align */
}
</style>
