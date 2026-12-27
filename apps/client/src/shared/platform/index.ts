import { isTauri } from '@tauri-apps/api/core'

export { isTauri as isNativeApp }
export { type AiConnectionCheck, type AiSettings, type AiSettingsChange, type AiSettingsConfig, checkAiConnection, readAiSettings, saveAiSettings } from './ai-admin'
export { type BackgroundArtworkLabel, type BackgroundArtworkQueue, backgroundFileLimit, clearAmbientBackground, readAmbientBackground, readBackgroundArtworkQueue, readBackgroundQueuePreview, readBackgroundVariant, saveAmbientBackground } from './ambient-background'
export { androidAccount, type AndroidAccountView, type AndroidCatalogPage, type AndroidCollectionKind, type AndroidCollectionPage, type AndroidConflict, type AndroidConflictStream, type AndroidDevice, type AndroidDevices, type AndroidLikeView, type AndroidPlaylistList, type AndroidPlaylistMutation, type AndroidPlaylistView, type AndroidRecordingView, type AndroidSyncView } from './android-account'
export { androidBackground } from './android-background'
export { type AndroidArtist, androidBrowse, type AndroidBrowsePage, type AndroidRelease, type AndroidSearchItem, type AndroidTrack } from './android-browse'
export { type AndroidAcquisition, type AndroidAudioSource, type AndroidAudioSourcePolicy, androidAudioSources, type AndroidAudioSourceSettings, type AndroidDownloadControl, type AndroidDownloadRow, androidDownloads, type AndroidDownloadSettings, type AndroidDownloadSnapshot, type AndroidUpgrade } from './android-downloads'
export { type AndroidLyrics, androidLyrics } from './android-lyrics'
export { type AndroidArtworkWork, androidMediaWork, type AndroidMediaWork, type AndroidMediaWorkKind, type AndroidMediaWorkRow } from './android-media-work'
export { type AndroidHistory, androidPersonal, type AndroidRadio, type AndroidRecommendation, type AndroidRecommendationItem, type AndroidStat, type AndroidStatDimension, type AndroidStation } from './android-personal'
export { androidPlayback, type AndroidPlaybackControl, type AndroidPlaybackEntry, type AndroidPlaybackSnapshot, type AndroidPlaybackSource } from './android-playback'
export { type AudioAction, type AudioSnapshot, type CollectionListeningContext, collectionListeningContext, controlAudio, openAudioFile } from './audio'
export {
  type Account, type AccountDevice, type AccountPairingQr, type AccountPairingStatus, approveAccountPairing, canAdminister, cancelAccountPairing, changeAccountUsername, connectAccount, createAccountPairing, isSessionInvalidated, logoutAccount, readAccount,
  readAccountDevices, readAccountPairing, requiresProfileRefresh, revokeAccountDevice,
} from './auth'
export { type ArtistIdentity, type CatalogDestination, type CatalogEntry, type CatalogFilter, type CatalogNavigationDestination, type CatalogSearchEntry, type CatalogTrack, type CatalogView, type DiscoveryDestination, importMetadataRelease, type LocalCatalogView, type MetadataCandidate, readCatalogPage, readCatalogSearchPage, readDiscoveryAlbum, readFollowedArtist, readFollowedArtists, readSavedAlbum, releaseDestination, type SavedAlbumState, searchMetadata, setDiscoveryAlbum, setFollowedArtist, setSavedAlbum } from './catalog'
export type { AlbumCredit, AlbumDraft, AlbumEdition, AlbumGroup, AlbumState, AlbumTrackPlacement } from './catalog-album-admin'
export { readAdminAlbum, saveAdminAlbum } from './catalog-album-admin'
export {
  archiveAdminArtist, type ArtistArchivePlan, type ArtistCandidate, type ArtistState, confirmExactArtistLink,
  type ExactArtistLinkPreview, previewArtistArchive, previewArtistName, previewExactArtistLink,
  readAdminArtist, readArtistProfile, saveAdminArtist, validateArtistArchive,
} from './catalog-artist-admin'
export * from './catalog-artwork-admin'
export {
  previewAdminRecording, readAdminRecording, type RecordingAdminState, type RecordingCredit, type RecordingDraft,
  type RecordingMembership, type RecordingPosition, type RecordingPreview, saveAdminRecording,
} from './catalog-recording-admin'
export * from './central-source-policy'
export { discoverCatalog, type DiscoveryAlbum, type DiscoveryArtist, type DiscoveryRequest, type DiscoveryResult, type DiscoveryTrack, readDiscoverySource, rememberDiscoverySource } from './discovery'
export { cancelDownload, type DownloadItem, type DownloadPhase, type DownloadStatus, openManagedAudio, readDownloads, readDownloadStatus, removeDownload, startDownload, upgradeDownload } from './downloads'
export { pickCollectionFile, type PickedCollectionFile } from './files'
export { importMetadataPlan, type ImportMetadataSource, queryImportMetadata, readImportMetadataConfig } from './importMetadata'
export { cancelYandexLogin, confirmImport, connectYandex, disconnectYandex, type ImportConfirmResult, type ImportItemInput, type ImportPreviewResult, type ImportSource, openYandexDevicePage, pollYandexLogin, previewImport, readYandexCollections, readYandexPlaylist, readYandexSaved, readYandexTracks, startYandexLogin, type YandexCode, type YandexCollection, type YandexSavedItem, type YandexSnapshot, type YandexStatus, yandexStatus, type YandexTrack } from './imports'
export { invoke } from './invoke'
export { type LikeConflict, readLikeConflicts, resolveLike, setLiked } from './likes'
export { draftTitle, type LocalAudioDraft } from './local-audio-draft'
export * from './local-audio-scan'
export { checkMusicSource, type ExternalPublication, type ExternalTrack, lookupMusicSources, type MusicProvider, type MusicSearchProvider, openCatalogSource, openExternalAudio, publishExternalRecording, requestExternalAction, searchMusic } from './music'
export { nativePlaybackSources, type PlaybackSources } from "./playbackSources"
export { createPlaylist, deletePlaylist, editPlaylist, insertPlaylistTrack, movePlaylistItem, type Playlist, type PlaylistItem, readPlaylistItems, readPlaylists, removePlaylistItem } from './playlists'
export {
  changeRecommendationJob, enqueueRecommendationJobs, previewRecommendationTuning, readRecommendationHistory,
  readRecommendationJobs, readRecommendationSettings, readRecommendationTuning, type RecommendationDiagnosticsHistory,
  type RecommendationGenerationPolicy, type RecommendationJob, type RecommendationJobInput,
  type RecommendationRule, type RecommendationSettings, type RecommendationSettingsChange, type RecommendationTuning,
  type RecommendationTuningChange, saveRecommendationSettings, saveRecommendationTuning,
} from './recommendation-admin'
export { createPlatformAdapter, getNativeRuntime, type PlatformAdapter, type PlatformCapabilities, platformCapabilities, providePlatformAdapter, type RuntimeInfo, usePlatformAdapter, usePlatformCapabilities } from './runtime'

export { type PlatformServices, type PlaybackTransport, requirePlatformService } from './services'
export { type AudioProviderId, type DomainRole, type ObservedSourceDomain, probeMusicProvider, readMusicSources, saveMusicSources, type SourceAction, type SourceChoice, type SourcePolicies, type SourceSettingsRow, type SourceSettingsSnapshot, type SourceSkipReason } from './source-settings'
export { readSourceStatistics, readStorageSourceStatistics, type SourceInventory, type SourceOperationStats, type SourceOrigin, type SourceStatistics, type StatisticsOperation } from './source-statistics'
export { cancelStorageBatch, cancelStorageJob, clearStorageHistory, createStorageBatch, createStoragePairing, deleteStorageObject, forgetStorageNode, readStorageOverview, retryStorageJob, revokeStorageNode, type StorageDeleteCandidate, type StorageNode, type StorageOverview, type StoragePairing, type StoragePolicy, type StorageQueue, updateStorageNode, updateStoragePolicy } from './storage-admin'
export { type PlaylistCreationConflict, type PlaylistRemovalConflict, readPlaylistCreationConflicts, readPlaylistRemovalConflicts, resolvePlaylistCreation, resolvePlaylistRemoval, updateLibrarySnapshot } from './sync'
export { type PlaylistRenameConflict, readPlaylistRenameConflicts, resolvePlaylistRename } from './sync'

export { provideWindowChrome, useWindowChrome } from './windowChrome'
