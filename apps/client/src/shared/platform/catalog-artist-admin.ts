import type { components } from '@meowwave/api-client'
import { invoke } from './invoke'

type Schema = components['schemas']
type ArtistInput = Omit<Schema['AdminCatalogArtist'], 'kind'>
export type ArtistState = Schema['AdminCatalogState'] & { entity: Schema['AdminCatalogArtist'] }
export type ArtistCandidate = Schema['AdminArtistCandidate']
export type ArtistArchivePlan = Schema['AdminCatalogArchivePlan']

export function readAdminArtist(id: string) {
  return invoke<ArtistState>('catalog_artist_admin', { request: { operation: 'read', id } })
}

export function previewArtistName(name: string, except?: string) {
  return invoke<Schema['AdminArtistPreview']>('catalog_artist_admin', { request: { operation: 'duplicates', name, except } })
}

export function saveAdminArtist(artist: ArtistInput, requestId: string, current?: ArtistState) {
  const request = current
    ? { operation: 'update', artist, request_id: requestId, expected_revision: current.revision, id: current.id }
    : { operation: 'create', artist, request_id: requestId }
  return invoke<ArtistState>('catalog_artist_admin', { request })
}

export function previewArtistArchive(state: ArtistState) {
  return invoke<ArtistArchivePlan>('catalog_artist_admin', { request: { operation: 'preview_archive', id: state.id, expected_revision: state.revision } })
}

export async function archiveAdminArtist(planId: string, requestId: string) {
  // Replay the commit by its idempotency key without trying to validate a consumed plan.
  return invoke<ArtistState>('catalog_artist_admin', { request: { operation: 'archive', plan_id: planId, request_id: requestId } })
}

export function validateArtistArchive(planId: string) {
  return invoke<ArtistArchivePlan>('catalog_artist_admin', { request: { operation: 'validate_archive', plan_id: planId } })
}

export function readArtistProfile(id: string, localOnly: boolean, requireFresh = false) {
  return invoke<Pick<Schema['Artist'], 'id' | 'name' | 'alias_names' | 'biography' | 'language' | 'artwork'>>('catalog_artist_profile', { id, localOnly, ...(requireFresh ? { requireFresh: true } : {}) })
}

export type ExactArtistLinkPreview = Schema['AdminExactArtistLinkPreview']

export function previewExactArtistLink(id: string, candidateId: string) {
  return invoke<ExactArtistLinkPreview>('catalog_artist_admin', { request: { operation: 'preview_exact_link', id, candidate_id: candidateId } })
}

export function confirmExactArtistLink(id: string, candidate: ExactArtistLinkPreview, requestId: string) {
  return invoke<Schema['AdminExactArtistLinkResult']>('catalog_artist_admin', {
    request: {
      operation: 'confirm_exact_link', id, candidate_id: candidate.candidate_id,
      expected_discovery_ids: candidate.discovery_ids, request_id: requestId,
    },
  })
}
