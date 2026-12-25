import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { AudioSnapshot, ExternalTrack, PlaybackTransport } from '../../../shared/platform'
import { readDiscoverySourceOrder, resolveOrderedDiscoveryTrack } from '../../../features/discover-music'

export type PlaybackPhase = 'searching' | 'opening'

export function createPlaybackStop(control: PlaybackTransport['control']) {
  let stopping: Promise<AudioSnapshot> | undefined
  function stopPlayback(mediaFrom?: string) {
    const stop = () => control({ kind: 'stop', ...(mediaFrom ? { media_from: mediaFrom } : {}) })
    const request = stopping ? stopping.then(stop, stop) : stop()
    stopping = request
    const clear = () => { if (stopping === request) stopping = undefined }
    void request.then(clear, clear)
    return request
  }
  return { stop: stopPlayback, settled: () => stopping?.then(() => {}, () => {}) }
}

export async function openPlaybackAudio(
  transport: PlaybackTransport,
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
  if (!current()) return null
  if (entry.kind === 'catalog') {
    phase('opening')
    if (entry.localOnly) return transport.openManaged(entry.recording.id, generation, entry.listeningContext)
    const unlisten = await Promise.resolve().then(() => transport.observeResolution((nativeGeneration, nativePhase) => {
      if (current() && nativeGeneration === generation) phase(nativePhase)
    })).catch(() => undefined)
    try {
      if (!current()) return null
      return await transport.openCatalog(entry.recording.id, generation, true, entry.listeningContext)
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
    const saved = await transport.openManaged(options.savedId, generation, entry.listeningContext).catch(() => null)
    if (!current()) return null
    if (saved?.title && !saved.error && saved.state !== 'error') return saved
  }
  if (entry.kind === 'external') return transport.openExternal(entry.track, generation, entry.listeningContext)
  // Resolve the exact discovery identity in the native profile, even before
  // the webview inventory has loaded. Known catalog audio includes Storage.
  const knownId = options.savedId ?? (await transport.readDiscoveryRecording(entry.track.id).catch(() => null))?.id
  if (!current()) return null
  const canonicalId = knownId ?? (await transport.materializeDiscovery(entry.track.id).catch(() => null))?.id
  if (!current()) return null
  if (canonicalId) {
    phase('opening')
    // A materialized recording is resolved by Storage's own SearchPlan.
    // Do not retry its failed acquisition with a second client search.
    return transport.openCatalog(canonicalId, generation, true, entry.listeningContext)
  }
  // Metadata providers can lack an importable canonical identity. Match a
  // descriptor as metadata only; openExternal now acquires through Storage.
  phase('opening')
  let snapshot: AudioSnapshot | null = null
  const attempted = new Set<string>()
  async function accept(candidate: ExternalTrack) {
    const key = `${candidate.provider}:${candidate.external_id}`
    if (!current() || attempted.has(key)) return false
    attempted.add(key)
    phase('opening')
    try {
      const next = await transport.openExternal(candidate, generation, entry.listeningContext)
      if (!current() || !next?.title || next.error || next.state === 'error') return false
      snapshot = next
      options.source(candidate)
      return true
    } finally {
      if (current() && !snapshot) phase('searching')
    }
  }
  const order = await readDiscoverySourceOrder('playback', transport.sources)
  if (options.preparedSource && order.passes[0]?.allows(options.preparedSource.provider)
    && await accept(options.preparedSource).catch(() => false)) return snapshot
  if (!current()) return null
  async function acceptPreview(candidate: ExternalTrack) {
    if (!current() || candidate.duration_ms == null || entry.kind !== 'discovery') return false
    phase('opening')
    try {
      const next = await transport.openExternal(candidate, generation, undefined, {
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
  const success = await resolveOrderedDiscoveryTrack(
    order, entry.track, accept, current, generation, () => { if (current()) phase('searching') }, undefined, acceptPreview, transport.sources,
  )
  if (current() && !order.passes.length && order.candidates.some(provider => order.reason(provider) === 'central_disabled')) {
    throw new Error('PLAYBACK_SOURCES_BLOCKED')
  }
  return success ? snapshot : null
}
