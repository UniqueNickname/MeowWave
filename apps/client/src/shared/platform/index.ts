import { invoke, isTauri } from '@tauri-apps/api/core'

export { isTauri as isNativeApp }
export {
  connectAccount, logoutAccount, readAccount, readAccountDevices, revokeAccountDevice,
  type Account, type AccountDevice,
} from './auth'
export { readCatalogPage, type CatalogEntry, type CatalogFilter, type CatalogTrack, type CatalogView } from './catalog'
export { controlAudio, openAudioFile, type AudioAction, type AudioSnapshot } from './audio'
export { createPlaylist, insertPlaylistTrack, readPlaylistItems, readPlaylists, type Playlist, type PlaylistItem } from './playlists'

export interface RuntimeInfo {
  platform: string
  architecture: string
  version: string
}

export async function getNativeRuntime(): Promise<RuntimeInfo | null> {
  if (!isTauri()) return null

  try {
    return await invoke<RuntimeInfo>('native_runtime')
  } catch {
    throw new Error('NATIVE_RUNTIME_UNAVAILABLE')
  }
}
