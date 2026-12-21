/**
 * Lyrics API transport (api-client/Tauri, docs/SHARED_CLIENT.md).
 *
 * The native lyrics module (MW-06/07) resolves a query through the provider
 * license, builds the LRCLIB URL and maps the response. This adapter exposes
 * the native command as a typed frontend contract with stable error codes.
 * Disabled providers never perform network calls; offline reads only permitted
 * cached text (ADR-13, docs/LYRICS.md).
 */

import type { LyricsErrorCode, LyricsQuery, LyricsText, LyricsVariant } from './types'
import { isTauri } from '@tauri-apps/api/core'
import { invoke } from '../../../shared/platform'

export interface LyricsBackfillPlan {
  deferred_until: number[]
  wait_ms: number
}

/** Inspect durable native outcomes before displaying a background search. */
export async function planLyricsBackfill(queries: LyricsQuery[]): Promise<LyricsBackfillPlan> {
  const candidates = queries.map(({ recording_id, preference_id: _, ...query }) => ({ recording_id, query }))
  return invoke<LyricsBackfillPlan>('lyrics_backfill_plan', { candidates })
}

export interface NativeLyricsResponse {
  text: LyricsText | null
  error: LyricsErrorCode | null
  cached: boolean
  provider?: 'lrc_red'
  automatic_id?: string
  variants?: LyricsVariant[]
}

/**
 * Resolve a lyrics query through the native command. The native side checks
 * the provider gate/license/capabilities, builds the LRCLIB URL, fetches the
 * response and maps it (LRC preferred over plain). Fixture-testable without
 * network.
 */
export async function resolveLyrics(query: LyricsQuery): Promise<NativeLyricsResponse> {
  if (!isTauri()) {
    // Browser preview: no native lyrics contract available.
    return { text: null, error: 'LYRICS_PROVIDER_DISABLED', cached: false }
  }

  try {
    const { recording_id: recordingId, preference_id: _, ...metadata } = query
    return await invoke<NativeLyricsResponse>('lyrics_resolve', { query: metadata, recordingId: recordingId ?? null })
  } catch {
    throw new Error('LYRICS_NATIVE_UNAVAILABLE')
  }
}

/**
 * Read the permitted offline cache for a recording. Offline reading is
 * permitted only when the provider license allows cache and offline
 * (ADR-13, docs/LYRICS.md). Returns null when no cache entry exists.
 */
export async function readOfflineLyrics(recordingId: string): Promise<LyricsText | null> {
  if (!isTauri()) return null

  try {
    return await invoke<LyricsText | null>('lyrics_offline_cache', { recordingId })
  } catch {
    throw new Error('LYRICS_CACHE_UNAVAILABLE')
  }
}
