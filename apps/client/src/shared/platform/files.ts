import { invoke } from '@tauri-apps/api/core'

export interface PickedCollectionFile {
  file_name: string
  contents_base64: string
}

export function pickCollectionFile(): Promise<PickedCollectionFile | null> {
  return invoke('collection_file_pick')
}
