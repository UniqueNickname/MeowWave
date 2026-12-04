import { invoke } from '@tauri-apps/api/core'

export function updateLibrarySnapshot(operationId: string): Promise<void> {
  return invoke('sync_snapshot', { operationId })
}
