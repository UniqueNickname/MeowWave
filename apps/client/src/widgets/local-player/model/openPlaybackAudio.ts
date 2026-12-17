import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { AudioSnapshot, ExternalTrack } from '../../../shared/platform'
import { resolveDiscoveryTrack } from '../../../features/discover-music'
import { controlAudio, openCatalogSource, openExternalAudio, openManagedAudio } from '../../../shared/platform'
import { observeAudioResolution } from '../../../shared/platform/audio'
import { readDiscoveryRecording } from '../../../shared/platform/catalog'

export type PlaybackPhase = 'searching' | 'opening'

export function createPlaybackStop() {
  let stopping: Promise<AudioSnapshot> | undefined
  return (mediaFrom?: string) => {
    const stop = () => controlAudio({ kind: 'stop', ...(mediaFrom ? { media_from: mediaFrom } : {}) })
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
    preparedSource?: ExternalTrack
    generation?: number
    current: () => boolean
    phase: (phase: PlaybackPhase) => void
    source: (source: ExternalTrack) => void
  },
): Promise<AudioSnapshot | null> {
  const { current, generation, phase } = options
  if (entry.kind === 'catalog') {
    phase('opening')
    const unlisten = await Promise.resolve().then(() => observeAudioResolution((nativeGeneration, nativePhase) => {
      if (current() && nativeGeneration === generation) phase(nativePhase)
    })).catch(() => undefined)
    try {
      if (!current()) return null
      return await openCatalogSource(entry.recording.id, generation, true, entry.listeningContext)
    } finally {
      try {
        await unlisten?.()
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
  // Resolve the exact discovery identity in the native profile, even before
  // the webview inventory has loaded. Known catalog audio includes Storage.
  const knownId = options.savedId ?? (await readDiscoveryRecording(entry.track.id).catch(() => null))?.id
  if (!current()) return null
  if (knownId) {
    phase('opening')
    const saved = await openCatalogSource(knownId, generation, false, entry.listeningContext).catch(() => null)
    if (!current()) return null
    if (saved?.title && !saved.error && saved.state !== 'error') return saved
  }
  phase('opening')
  let snapshot: AudioSnapshot | null = null
  const attempted = new Set<string>()
  async function accept(candidate: ExternalTrack) {
    const key = `${candidate.provider}:${candidate.external_id}`
    if (!current() || attempted.has(key)) return false
    attempted.add(key)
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
  }
  if (options.preparedSource && await accept(options.preparedSource).catch(() => false)) return snapshot
  if (!current()) return null
  async function acceptPreview(candidate: ExternalTrack) {
    if (!current() || candidate.duration_ms == null || entry.kind !== 'discovery') return false
    phase('opening')
    try {
      const next = await openExternalAudio(candidate, generation, undefined, {
        expected_ms: entry.track.duration_ms, actual_ms: candidate.duration_ms, title: entry.track.title,
      })
      if (!current() || !next?.title || next.error || next.state === 'error') return false
      snapshot = next
      // Do not expose this candidate as the resolved source for a later download.
      return true
    } finally {
      if (current() && !snapshot) phase('searching')
    }
  }
  const success = await resolveDiscoveryTrack(
    entry.track, accept, current, generation, () => { if (current()) phase('searching') }, undefined, acceptPreview,
  )
  return success ? snapshot : null
}
