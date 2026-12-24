import { invoke } from './invoke'

export type AndroidAccountView =
  | { state: 'signed_out' }
  | { state: 'pairing', server_url: string, device_name: string, code: string | null, expires_at: string | null }
  | { state: 'signed_in', server_id: string, server_url: string, account_id: string, username: string, device_id: string, must_change_password: boolean, offline: boolean, notice: string | null }

export interface AndroidSyncView {
  state: 'syncing' | 'ready' | 'offline' | 'offline_empty'
  recordings: number
  playlists: number
  likes: number
  pending: number
  conflicts: number
  staged: number
}

export interface AndroidDevice {
  id: string
  name: string
  platform: 'android' | 'windows'
  last_seen_at: string
  revoked_at: string | null
}

export interface AndroidDevices {
  current_device_id: string
  items: AndroidDevice[]
  next_cursor: string | null
}

export type AndroidCollectionKind = 'save_album' | 'follow_artist'
export type AndroidConflictStream = 'like' | 'save_album' | 'follow_artist' | 'playlist'

export type AndroidPlaylistMutation =
  | { action: 'create', title: string, description?: string }
  | { action: 'edit', title?: string, description?: string, cover?: string }
  | { action: 'delete' }
  | { action: 'insert', recording_id: string, after_item_id?: string | null }
  | { action: 'move', item_id: string, after_item_id?: string | null }
  | { action: 'remove', item_id: string }

export interface AndroidPlaylistView {
  playlist_id: string
  playlist: Record<string, unknown> | null
  items: Record<string, unknown>[]
  next_offset: number | null
  pending: boolean
  conflict: boolean
}

export interface AndroidPlaylistList {
  items: Record<string, unknown>[]
  next_offset: number | null
}

export interface AndroidConflict {
  stream: string
  kind: string
  entity_id: string
  operation: { op_id: string, payload: Record<string, unknown> }
  receipt: { status: string, code?: string, current?: Record<string, unknown> }
}

export interface AndroidRecordingView {
  requested_id: string
  canonical_id: string
  recording: Record<string, unknown> | null
}

export interface AndroidCatalogPage {
  items: Record<string, unknown>[]
  next_key: string | null
}

export interface AndroidCollectionPage {
  items: Array<{ entity_id: string, pending: boolean, conflict: boolean, metadata: Record<string, unknown> | null }>
  next_offset: number | null
}

export interface AndroidLikeView {
  active: boolean
  version: number
  pending: boolean
  conflict: boolean
}

// Only sanitized account state crosses IPC; camera payload and credentials are handled natively.
export const androidAccount = {
  recording: (recordingId: string) => invoke<AndroidRecordingView>('android_sync_recording', { recordingId }),
  catalogPage: (kind: 'recording' | 'release', after: string | null = null, limit = 50) => invoke<AndroidCatalogPage>('android_sync_catalog_page', { kind, after, limit }),
  collectionPage: (kind: 'like' | AndroidCollectionKind, offset = 0, limit = 50) => invoke<AndroidCollectionPage>('android_sync_collection_page', { kind, offset, limit }),
  collectionState: (kind: AndroidCollectionKind, entityId: string) => invoke<AndroidLikeView>('android_sync_collection_state', { kind, entityId }),
  setCollection: (kind: AndroidCollectionKind, entityId: string, active: boolean) => invoke<AndroidLikeView>('android_sync_set_collection', { kind, entityId, active }),
  playlistMutate: (playlistId: string | null, mutation: AndroidPlaylistMutation) => invoke<AndroidPlaylistView>('android_sync_playlist_mutate', { playlistId, mutation }),
  playlistRead: (playlistId: string, offset = 0, limit = 50) => invoke<AndroidPlaylistView>('android_sync_playlist_read', { playlistId, offset, limit }),
  playlistList: (offset = 0, limit = 50) => invoke<AndroidPlaylistList>('android_sync_playlist_list', { offset, limit }),
  conflicts: () => invoke<{ items: AndroidConflict[] }>('android_sync_conflicts'),
  discardConflict: (stream: AndroidConflictStream, entityId: string) => invoke<AndroidSyncView>('android_sync_discard_conflict', { stream, entityId }),
  retryConflict: (stream: AndroidConflictStream, entityId: string) => invoke<AndroidSyncView>('android_sync_retry_conflict', { stream, entityId }),
  syncStatus: () => invoke<AndroidSyncView | null>('android_sync_status'),
  wakeSync: () => invoke<void>('android_sync_wake'),
  setLike: (recordingId: string, active: boolean) => invoke<AndroidLikeView>('android_sync_set_like', { recordingId, active }),
  likeState: (recordingId: string) => invoke<AndroidLikeView>('android_sync_like_state', { recordingId }),
  changeServer: (serverUrl: string, password: string) => invoke<AndroidAccountView>('android_auth_change_server', { serverUrl, password }),
  devices: (cursor: string | null = null) => invoke<AndroidDevices>('android_auth_devices', { cursor }),
  revokeDevice: (deviceId: string) => invoke<void>('android_auth_revoke_device', { deviceId }),
  status: () => invoke<AndroidAccountView>('android_auth_status'),
  login: (serverUrl: string, username: string, password: string) =>
    invoke<AndroidAccountView>('android_auth_login', { serverUrl, username, password }),
  scan: (prompt: string) => invoke<AndroidAccountView>('android_auth_scan', { prompt }),
  claim: () => invoke<AndroidAccountView>('android_auth_claim'),
  poll: () => invoke<AndroidAccountView>('android_auth_poll'),
  cancel: () => invoke<AndroidAccountView>('android_auth_cancel'),
  logout: () => invoke<AndroidAccountView>('android_auth_logout'),
  changePassword: (currentPassword: string, newPassword: string) =>
    invoke<AndroidAccountView>('android_auth_change_password', { currentPassword, newPassword }),
}
