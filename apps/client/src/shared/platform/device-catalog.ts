import { readonly, ref } from 'vue'
import { invoke } from './invoke'

export interface DeviceCatalogStatus {
  state: 'ready' | 'disabled' | 'unavailable' | 'invalid' | 'incompatible'
  path: string | null
  version: number | null
  bytes: number | null
  generation: string | null
  can_restore: boolean
}

const revision = ref(0)
export const deviceCatalogRevision = readonly(revision)

export function readDeviceCatalog(): Promise<DeviceCatalogStatus> {
  return invoke('device_catalog_status')
}

export async function changeDeviceCatalog(change: 'choose' | 'disconnect' | 'restore'): Promise<DeviceCatalogStatus> {
  const status = await invoke<DeviceCatalogStatus>('device_catalog_change', { change })
  revision.value++
  return status
}
