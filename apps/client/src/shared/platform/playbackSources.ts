import type { MusicTraceTrack } from './music'
import { discoverCatalog, matchDiscoveryCandidates, readDiscoverySource, rememberDiscoverySource } from './discovery'
import { invoke } from './invoke'
import { reportMusicResolution, searchMusic } from './music'
import { readAutomaticSources } from './source-settings'

/** Native I/O used by the existing discovery matching policy. */
export const nativePlaybackSources = {
  readMusicSources: readAutomaticSources,
  discoverCatalog,
  matchDiscoveryCandidates,
  readDiscoverySource,
  rememberDiscoverySource,
  reportMusicResolution,
  searchMusic,
  readTracePreference: () => invoke<{ enabled: boolean }>('music_search_trace'),
  writeTrace: (track: MusicTraceTrack, event: object) => invoke<void>('music_search_trace', { track, event }),
}

export type PlaybackSources = typeof nativePlaybackSources
