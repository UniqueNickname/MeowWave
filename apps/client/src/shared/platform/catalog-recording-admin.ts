import type { components } from '@meowwave/api-client'
import { invoke } from './invoke'

type Schema = components['schemas']
export type RecordingAdminState = Omit<Schema['AdminCatalogState'], 'entity'> & { entity: Schema['AdminCatalogRecording'] }
export type RecordingDraft = Schema['AdminCatalogRecordingMutationData']
export type RecordingMembership = Schema['AdminRecordingMembership']
export type RecordingPreview = Schema['AdminRecordingPreview']
export type RecordingPosition = Schema['AdminRecordingPosition']
export type RecordingCredit = Schema['AdminCatalogRecordingCredit']

export function readAdminRecording(id: string) {
  return invoke<RecordingAdminState>('catalog_recording_admin', { request: { operation: 'read', id } })
}

export function previewAdminRecording(draft: RecordingDraft) {
  return invoke<RecordingPreview>('catalog_recording_admin', { request: { operation: 'preview', draft } })
}

export function saveAdminRecording(draft: RecordingDraft, requestId: string) {
  return invoke<RecordingAdminState>('catalog_recording_admin', { request: { operation: 'save', draft, request_id: requestId } })
}
