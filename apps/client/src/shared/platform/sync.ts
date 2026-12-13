import { invoke } from '@tauri-apps/api/core'

export function updateLibrarySnapshot(operationId: string): Promise<void> {
  return invoke('sync_snapshot', { operationId })
}

export interface PlaylistRemovalConflict {
  op_id: string
  item_id: string | null
  action: 'insert' | 'move' | 'remove' | 'delete'
  playlist_id: string
  playlist_title: string | null
  track_title: string | null
  current_revision: number | null
}

export function readPlaylistRemovalConflicts(): Promise<PlaylistRemovalConflict[]> {
  return invoke('playlist_removal_conflicts')
}

export function resolvePlaylistRemoval(operationId: string, revision: number | null): Promise<void> {
  return invoke('resolve_playlist_removal', { operationId, revision })
}

export interface PlaylistCreationConflict {
  op_id: string
  title: string
  server_title: string | null
}

export function readPlaylistCreationConflicts(): Promise<PlaylistCreationConflict[]> {
  return invoke('playlist_creation_conflicts')
}

export function resolvePlaylistCreation(operationId: string, action: 'discard' | 'retry'): Promise<void> {
  return invoke('resolve_playlist_creation', { operationId, action })
}

export interface PlaylistRenameConflict {
  op_id: string
  title: string | null
  server_title: string | null
  description: string | null
  server_description: string | null
  cover?: string | null
  server_cover?: string | null
  current_revision: number | null
  can_retry: boolean
}

export function readPlaylistRenameConflicts(): Promise<PlaylistRenameConflict[]> {
  return invoke('playlist_rename_conflicts')
}

export function resolvePlaylistRename(conflict: PlaylistRenameConflict, action: 'discard' | 'retry'): Promise<void> {
  return invoke('resolve_playlist_rename', { operationId: conflict.op_id, action, revision: conflict.current_revision })
}
