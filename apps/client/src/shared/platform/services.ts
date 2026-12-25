import type { controlAudio, observeAudioResolution, openAudioFile } from './audio'
import type { connectAccount, logoutAccount, readAccount } from './auth'
import type { readDiscoveryRecording } from './catalog'
import type { importDiscoveryRecording } from './discovery'
import type { cancelDownload, openManagedAudio, readDownloads, readDownloadStatus, removeDownload, startDownload } from './downloads'
import type { pickCollectionFile, PickedCollectionFile } from './files'
import type { checkMusicSource, openCatalogSource, openExternalAudio, prefetchCatalogSource } from './music'
import type { PlaybackSources } from './playbackSources'

/** Platform-owned behavior; consumers must not infer availability from OS labels. */
export interface PlaybackTransport {
  control: typeof controlAudio
  openRecording: typeof openAudioFile
  openManaged: typeof openManagedAudio
  openCatalog: typeof openCatalogSource
  openExternal: typeof openExternalAudio
  prepareCatalog: typeof prefetchCatalogSource
  checkSource: typeof checkMusicSource
  readDiscoveryRecording: typeof readDiscoveryRecording
  materializeDiscovery: typeof importDiscoveryRecording
  observeResolution: typeof observeAudioResolution
  sources: PlaybackSources
}

export interface PlatformServices {
  playback: PlaybackTransport
  mediaSession: {
    publish: (track: { generation: number; title: string; artist: string; album: string }) => Promise<void>
    subscribe: (onAction: (action: 'play' | 'pause' | 'next' | 'previous') => void) => Promise<() => void>
  }
  managedStorage: { list: typeof readDownloads; remove: typeof removeDownload }
  fileAccess: { pickCollection: typeof pickCollectionFile; readDocument: (handle: string) => Promise<PickedCollectionFile> }
  secureCredentials: { connect: typeof connectAccount; profile: typeof readAccount; logout: typeof logoutAccount }
  notifications: {
    show: (item: { id: string; title: string; body: string }) => Promise<void>
    dismiss: (id: string) => Promise<void>
  }
  downloads: { start: typeof startDownload; cancel: typeof cancelDownload; status: typeof readDownloadStatus }
  background: {
    schedule: (job: { key: string; kind: 'sync' | 'download' }) => Promise<void>
    cancel: (key: string) => Promise<void>
    subscribe: (onState: (state: 'foreground' | 'background') => void) => Promise<() => void>
  }
}

export function requirePlatformService<T>(service: T | undefined): T {
  if (!service) throw new Error('PLATFORM_FEATURE_UNAVAILABLE')
  return service
}
