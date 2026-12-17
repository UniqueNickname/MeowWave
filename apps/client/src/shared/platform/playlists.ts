import type { components } from '@meowwave/api-client'
import type { CatalogTrack } from './catalog'
import { invokeCollectionRead } from './collectionRead'
import { invoke } from './invoke'

type SyncStatus = 'pending' | 'conflict'
export type Playlist = components['schemas']['Playlist'] & {
  pending_removals?: number; pending_insertions?: number
  creation_status?: SyncStatus; metadata_status?: SyncStatus
}
export type PlaylistItem = Omit<components['schemas']['PlaylistItem'], 'recording'> & { recording?: CatalogTrack | null; pending_insertion?: boolean }

interface PlaylistPage {
  items: Playlist[]
  next_cursor: string | null
  cached: boolean
}

export function readPlaylists(cursor: string | null): Promise<PlaylistPage> {
  return invoke('playlist_page', { cursor })
}

export function createPlaylist(input: { id: string; title: string; description?: string }, operationId: string, cached = false): Promise<Playlist> {
  return invoke('playlist_create', { input, operationId, ...(cached ? { cached } : {}) })
}

export function editPlaylist(playlistId: string, operationId: string, baseVersion: number, patch: { title?: string; description?: string; cover?: string }): Promise<Playlist> {
  return invoke('playlist_rename', { playlistId, operationId, baseVersion, ...patch })
}

export function deletePlaylist(playlistId: string, operationId: string, baseVersion: number): Promise<void> {
  return invoke('playlist_delete', { playlistId, operationId, baseVersion })
}

export function readPlaylistItems(playlistId: string, version: number | null, cursor: string | null, localOnly = false, signal?: AbortSignal) {
  return invokeCollectionRead<{ playlist: Playlist; items: PlaylistItem[]; next_cursor: string | null; cached: boolean; pending_moves?: boolean }>('playlist_items', { playlistId, version, cursor, ...(localOnly ? { localOnly } : {}) }, signal)
}

export function insertPlaylistTrack(playlistId: string, operationId: string, input: {
  action: 'insert'; item_id: string; recording_id: string; base_version: number
}, cached = false) {
  return invoke<Playlist>('playlist_insert', { playlistId, operationId, input, ...(cached ? { cached } : {}) })
}

export function removePlaylistItem(playlistId: string, operationId: string, itemId: string, baseVersion: number, cached = false) {
  return invoke<Playlist>('playlist_remove', { playlistId, operationId, itemId, baseVersion, ...(cached ? { cached } : {}) })
}

export function movePlaylistItem(playlistId: string, operationId: string, itemId: string, afterItemId: string | null, baseVersion: number, cached = false) {
  return invoke<Playlist>('playlist_move', { playlistId, operationId, itemId, afterItemId, baseVersion, ...(cached ? { cached } : {}) })
}
