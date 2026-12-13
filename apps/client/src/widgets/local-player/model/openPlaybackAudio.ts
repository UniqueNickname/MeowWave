import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { AudioSnapshot, ExternalTrack } from '../../../shared/platform'
import { listen } from '@tauri-apps/api/event'
import { resolveDiscoveryTrack } from '../../../features/discover-music'
import { controlAudio, openCatalogSource, openExternalAudio, openManagedAudio } from '../../../shared/platform'

export type PlaybackPhase = 'searching' | 'opening'

export function createPlaybackStop() {
  let stopping: Promise<AudioSnapshot> | undefined
  const stop = () => controlAudio({ kind: 'stop' })
  return () => {
    const request = stopping ? stopping.then(stop, stop) : stop()
    stopping = request
    const clear = () => { if (stopping === request) stopping = undefined }
    void request.then(clear, clear)
    return request
  }
}

export async function openPlaybackAudio(
  entry: PlaybackTrack,
  options: {
    savedId?: string
    generation?: number
    current: () => boolean
    phase: (phase: PlaybackPhase) => void
    source: (source: ExternalTrack) => void
  },
): Promise<AudioSnapshot | null> {
  const { current, generation, phase } = options
  if (entry.kind === 'catalog') {
    phase('opening')
    const unlisten = await Promise.resolve().then(() => listen<{ generation: number; phase: PlaybackPhase }>('meowwave-audio-resolution', ({ payload }) => {
      if (current() && payload.generation === generation) phase(payload.phase)
    })).catch(() => undefined)
    try {
      if (!current()) return null
      return await openCatalogSource(entry.recording.id, generation, true, entry.listeningContext)
    } finally {
      try {
        unlisten?.()
      } catch {
        // Playback remains usable if the native event listener has already been removed.
      }
    }
  }
  if (options.savedId) {
    phase('opening')
    const saved = await openManagedAudio(options.savedId, generation, entry.listeningContext).catch(() => null)
    if (!current()) return null
    if (saved?.title && !saved.error && saved.state !== 'error') return saved
  }
  if (entry.kind === 'external') return openExternalAudio(entry.track, generation, entry.listeningContext)
  phase('opening')
  let snapshot: AudioSnapshot | null = null
  const success = await resolveDiscoveryTrack(entry.track, async candidate => {
    phase('opening')
    try {
      const next = await openExternalAudio(candidate, generation, entry.listeningContext)
      if (!current() || !next?.title || next.error || next.state === 'error') return false
      snapshot = next
      options.source(candidate)
      return true
    } finally {
      if (current() && !snapshot) phase('searching')
    }
  }, current, generation, () => { if (current()) phase('searching') })
  return success ? snapshot : null
}
