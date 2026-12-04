import { invoke } from '@tauri-apps/api/core'

export function updateLibrarySnapshot(operationId: string): Promise<void> {
  return invoke('sync_snapshot', { operationId })
}

export interface PlaylistRemovalConflict {
  op_id: string
  item_id: string
  action: 'insert' | 'move' | 'remove'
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
