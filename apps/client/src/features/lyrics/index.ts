export { readOfflineLyrics, resolveLyrics } from './model/api'
export type {
  LyricsErrorCode,
  LyricsFormat,
  LyricsLine,
  LyricsPositionSubscription,
  LyricsProvider,
  LyricsQuery,
  LyricsText,
} from './model/types'
export { clampSeek, selectCurrentLine, useLyricsWorkspace } from './model/useLyricsWorkspace'
export { default as LyricsPanel } from './ui/LyricsPanel.vue'
