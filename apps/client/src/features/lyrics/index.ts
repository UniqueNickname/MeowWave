export type {
  LyricsErrorCode,
  LyricsFormat,
  LyricsLine,
  LyricsText,
  LyricsQuery,
  LyricsProvider,
  LyricsPositionSubscription,
} from './model/types'
export { useLyricsWorkspace, selectCurrentLine, clampSeek } from './model/useLyricsWorkspace'
export { resolveLyrics, readOfflineLyrics } from './model/api'
export { default as LyricsPanel } from './ui/LyricsPanel.vue'