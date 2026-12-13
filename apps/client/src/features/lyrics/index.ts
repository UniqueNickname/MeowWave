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
export type { LyricsWorkspace } from './model/useLyricsWorkspace'
export { clampSeek, selectCurrentLine, useLyricsWorkspace } from './model/useLyricsWorkspace'
export { default as LyricsPanel } from './ui/LyricsPanel.vue'
export { lyricsBackfillActivity } from './model/backfillActivity'
