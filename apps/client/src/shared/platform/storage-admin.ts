import type { components } from '@meowwave/api-client'
import { invoke } from './invoke'

export type StoragePolicy = components['schemas']['StoragePolicy']
export type StorageQueue = components['schemas']['StorageQueue']
export type StoragePairing = components['schemas']['StoragePairingCreated']
export interface StorageOverview {
  policy: StoragePolicy
  nodes: components['schemas']['StorageNodeList']
  queue: StorageQueue
}

export function readStorageOverview(): Promise<StorageOverview | null> {
  return invoke('storage_admin_overview')
}

export function updateStoragePolicy(policy: StoragePolicy): Promise<StoragePolicy> {
  return invoke('storage_admin_policy', { policy })
}

export function createStorageBatch(): Promise<components['schemas']['StorageBatchCreated']> {
  return invoke('storage_admin_batch')
}

export function cancelStorageBatch(batchId: string): Promise<components['schemas']['StorageQueueChanged']> {
  return invoke('storage_admin_cancel', { batchId })
}

export function clearStorageHistory(): Promise<components['schemas']['StorageQueueChanged']> {
  return invoke('storage_admin_clear_history')
}

export function cancelStorageJob(jobId: string): Promise<components['schemas']['StorageQueueChanged']> {
  return invoke('storage_admin_cancel_job', { jobId })
}

export function retryStorageJob(jobId: string): Promise<components['schemas']['StorageQueueChanged']> {
  return invoke('storage_admin_retry', { jobId })
}

export function createStoragePairing(
  nodeId: string,
  storageEndpoint: string,
  role: 'builtin' | 'external',
  displayName: string | null,
): Promise<StoragePairing> {
  return invoke('storage_admin_pairing', { nodeId, storageEndpoint, role, displayName })
}

export function revokeStorageNode(nodeId: string): Promise<void> {
  return invoke('storage_admin_revoke', { nodeId })
}

export function forgetStorageNode(nodeId: string): Promise<void> {
  return invoke('storage_admin_forget', { nodeId })
}

export type StorageNodeSettings = components['schemas']['StorageNodeSettings']

export type StorageNode = components['schemas']['StorageNode']

export function updateStorageNode(nodeId: string, settings: StorageNodeSettings): Promise<void> {
  return invoke('storage_admin_update_node', {
    nodeId,
    displayName: settings.display_name,
    preferred: settings.preferred,
    maxConcurrentJobs: settings.max_concurrent_jobs,
  })
}

export type StorageDeleteCandidate = components['schemas']['StorageDeleteCandidate']

export function deleteStorageObject(item: StorageDeleteCandidate): Promise<components['schemas']['StorageQueueChanged']> {
  return invoke('storage_admin_delete_object', {
    nodeId: item.node_id,
    objectKey: item.object_key,
    sizeBytes: item.size_bytes,
    references: item.references,
  })
}
