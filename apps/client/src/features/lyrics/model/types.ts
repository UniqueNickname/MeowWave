/**
 * Lyrics workspace types (docs/LYRICS.md, ADR-13).
 *
 * Mirrors the native `lyrics` module contract: provider capabilities, cache
 * policy, license rules and the stable error codes. The UI lane consumes these
 * types through the public API of this feature slice.
 */

export type LyricsFormat = 'plain' | 'lrc'

export interface LyricsLine {
  timestamp_ms?: number | null
  text: string
}

export interface LyricsText {
  format: LyricsFormat
  lines: LyricsLine[]
  offset_ms: number
}

export interface LyricsWord {
  start_ms: number
  end_ms: number
  from: number
  to: number
  reading?: string
}

export interface LyricsRow {
  end_ms?: number
  words?: LyricsWord[]
  annotations?: { kind: 'translation' | 'romanization'; language?: string | null; text: string }[]
  sections?: string[]
}

export type LyricsRows = Partial<Record<number, LyricsRow>>

export interface LyricsVariant {
  id: string
  source: 'lrclib' | 'lrc_red' | 'local_alignment'
  language?: string | null
  sync: 'plain' | 'line' | 'word' | 'syllable'
  cached: boolean
  text: LyricsText
  presentation?: { rows: LyricsRows }
}

export type LyricsErrorCode =
  | 'LYRICS_UNAVAILABLE'
  | 'LYRICS_FORMAT_UNSUPPORTED'
  | 'LYRICS_CACHE_EXPIRED'
  | 'LYRICS_LICENSE_DENIED'
  | 'LYRICS_PROVIDER_DISABLED'

export interface LyricsQuery {
  recording_id?: string
  /** Exact provider-scoped identity for an unsaved discovery result. */
  preference_id?: string
  title: string
  artist: string
  album?: string
  duration_ms?: number
  external_id?: string
  version_kind?: string
}

/**
 * Provider declaration: search mode and supported text formats. Cache rules
 * are stored together with the text; offline reading is permitted only by the
 * provider license (ADR-13, ADR-07).
 */
export interface LyricsProviderCapabilities {
  supports_plain: boolean
  supports_lrc: boolean
  search_by_metadata: boolean
  search_by_external_id: boolean
}

export type LyricsCachePolicy =
  | { kind: 'ttl'; ttl_ms: number }
  | { kind: 'permanent' }

export interface LyricsLicensePolicy {
  allow_display: boolean
  allow_cache: boolean
  allow_offline: boolean
  allow_commercial: boolean
}

export interface LyricsProvider {
  name: string
  capabilities: LyricsProviderCapabilities
  cache_policy: LyricsCachePolicy
  license: LyricsLicensePolicy
  enabled: boolean
}

/**
 * Playback subscription: the lyrics workspace tracks the player position so
 * the current line can be selected and auto-scroll can follow it. Position is
 * clamped to the known duration when one is available.
 */
export interface LyricsPositionSubscription {
  position_ms: number
  duration_ms?: number
  user_offset_ms: number
  can_seek?: boolean
  playing?: boolean
}

/**
 * The workspace state exposed by the composable: current line, format, error
 * code, offline cache availability and the auto-scroll/seek controls.
 */
export interface LyricsWorkspaceState {
  text: LyricsText | null
  format: LyricsFormat | null
  current_line: LyricsLine | null
  error: LyricsErrorCode | null
  offline_cached: boolean
  auto_scroll_paused: boolean
  seek_supported: boolean
}
