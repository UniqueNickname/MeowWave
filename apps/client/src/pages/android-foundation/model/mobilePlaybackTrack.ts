import type { AndroidPlaybackEntry, AndroidTrack } from '../../../shared/platform'
import { androidAccount } from '../../../shared/platform'

/** Enrich only the row whose action menu was requested. Never infer provider
 * IDs from the playback display strings: navigation requires real metadata. */
export async function mobilePlaybackTrack(entry: AndroidPlaybackEntry): Promise<AndroidTrack> {
  const fallback = { id: entry.recording_id, title: entry.title, artists: [], duration_ms: entry.duration_ms }
  try {
    const view = await androidAccount.recording(entry.recording_id)
    const recording = view.recording
    if (!recording || recording.id !== view.canonical_id || typeof recording.title !== 'string')
      return fallback
    const artists = Array.isArray(recording.artists)
      ? recording.artists.filter(person => typeof person?.id === 'string' && typeof person?.name === 'string')
      : []
    const metadata = recording.metadata && typeof recording.metadata === 'object'
      ? recording.metadata as AndroidTrack['metadata']
      : undefined
    return { ...fallback, id: view.canonical_id, title: recording.title, artists, metadata }
  } catch {
    return fallback
  }
}
