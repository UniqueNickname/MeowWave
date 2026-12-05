import { invoke } from '@tauri-apps/api/core'

export interface LikeConflict {
  recording_id: string
  title: string | null
  active: boolean
  current_active: boolean
  current_revision: number | null
}

export function setLiked(recordingId: string, operationId: string, active: boolean): Promise<void> {
  return invoke('set_liked', { recordingId, operationId, active })
}

export function readLikeConflicts(): Promise<LikeConflict[]> {
  return invoke('like_conflicts')
}

export function resolveLike(recordingId: string, revision: number | null): Promise<void> {
  return invoke('resolve_like', { recordingId, revision })
}
