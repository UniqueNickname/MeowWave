import type { components } from '@meowwave/api-client'
import { invoke } from './invoke'

type Schema = components['schemas']
export type AlbumGroup = Schema['AdminCatalogReleaseGroup']
export type AlbumEdition = Schema['AdminCatalogRelease']
export type AlbumState<E extends AlbumGroup | AlbumEdition> = Omit<Schema['AdminCatalogState'], 'entity'> & { entity: E }
export type AlbumDraft = Omit<Schema['AdminCatalogAlbumMutation'], 'operation'>
export type AlbumTrackPlacement = Schema['AdminCatalogTrackPlacement']
export type AlbumCredit = Schema['AdminCatalogReleaseCredit']

export function readAdminAlbum(kind: 'release', id: string): Promise<AlbumState<AlbumEdition>>
export function readAdminAlbum(kind: 'release_group', id: string): Promise<AlbumState<AlbumGroup>>
export function readAdminAlbum(kind: 'release' | 'release_group', id: string) {
  return invoke('catalog_album_admin', { request: { operation: 'read', kind, id } })
}

export function saveAdminAlbum(album: AlbumDraft, requestId: string) {
  return invoke<AlbumState<AlbumEdition>>('catalog_album_admin', { request: { operation: 'save', album, request_id: requestId } })
}
