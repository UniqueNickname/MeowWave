import { invoke, isTauri } from '@tauri-apps/api/core'

export { isTauri as isNativeApp }
export { type AudioAction, type AudioSnapshot, type CollectionListeningContext, collectionListeningContext, controlAudio, openAudioFile } from './audio'
export {
  type Account, type AccountDevice, connectAccount, isSessionInvalidated, logoutAccount, readAccount,
  readAccountDevices, requiresProfileRefresh, revokeAccountDevice,
} from './auth'
export { type ArtistIdentity, type CatalogDestination, type CatalogEntry, type CatalogFilter, type CatalogTrack, type CatalogView, type DiscoveryDestination, importMetadataRelease, type LocalCatalogView, type MetadataCandidate, readCatalogPage, readDiscoveryAlbum, readFollowedArtist, readFollowedArtists, readSavedAlbum, releaseDestination, type SavedAlbumState, searchMetadata, setDiscoveryAlbum, setFollowedArtist, setSavedAlbum } from './catalog'
export { discoverCatalog, type DiscoveryAlbum, type DiscoveryArtist, type DiscoveryRequest, type DiscoveryResult, type DiscoveryTrack, readDiscoverySource, rememberDiscoverySource } from './discovery'
export { cancelDownload, type DownloadItem, type DownloadPhase, type DownloadStatus, openManagedAudio, readDownloads, readDownloadStatus, removeDownload, startDownload } from './downloads'
export { pickCollectionFile, type PickedCollectionFile } from './files'
export { cancelYandexLogin, confirmImport, connectYandex, disconnectYandex, type ImportConfirmResult, type ImportItemInput, type ImportPreviewResult, type ImportSource, openYandexDevicePage, pollYandexLogin, previewImport, readSpotifyPlaylist, readYandexCollections, readYandexPlaylist, readYandexSaved, readYandexTracks, type SpotifySnapshot, type SpotifyTrack, startYandexLogin, type YandexCode, type YandexCollection, type YandexSavedItem, type YandexSnapshot, type YandexStatus, yandexStatus, type YandexTrack } from './imports'
export { type LikeConflict, readLikeConflicts, resolveLike, setLiked } from './likes'
export { checkMusicSource, type ExternalPublication, type ExternalTrack, lookupMusicSources, type MusicProvider, type MusicSearchProvider, openCatalogSource, openExternalAudio, publishExternalRecording, requestExternalAction, searchMusic } from './music'
export { createPlaylist, deletePlaylist, editPlaylist, insertPlaylistTrack, movePlaylistItem, type Playlist, type PlaylistItem, readPlaylistItems, readPlaylists, removePlaylistItem } from './playlists'
export { cancelStorageBatch, cancelStorageJob, clearStorageHistory, createStorageBatch, createStoragePairing, deleteStorageObject, forgetStorageNode, readStorageOverview, retryStorageJob, revokeStorageNode, type StorageDeleteCandidate, type StorageOverview, type StoragePairing, type StoragePolicy, type StorageQueue, updateStoragePolicy } from './storage-admin'
export { type PlaylistCreationConflict, type PlaylistRemovalConflict, readPlaylistCreationConflicts, readPlaylistRemovalConflicts, resolvePlaylistCreation, resolvePlaylistRemoval, updateLibrarySnapshot } from './sync'
export { type PlaylistRenameConflict, readPlaylistRenameConflicts, resolvePlaylistRename } from './sync'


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
