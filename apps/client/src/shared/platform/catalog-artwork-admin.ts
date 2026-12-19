import { isTauri } from '@tauri-apps/api/core'
import { reactive } from 'vue'
import { invoke } from './invoke'

export interface CatalogArtworkTarget {
  kind: 'artist' | 'release'
  id: string
}

export type ArtworkOption = 'caa_edition' | 'caa_group' | 'deezer_edition' | 'deezer_artist'
export interface ArtworkAdminState {
  revision: number
  locked: boolean
  selected: ArtworkOption | 'upload' | null
  options: { choice: ArtworkOption; variant: 'thumbnail'; max_pixels: number }[]
}
export type ArtworkEdit = { operation: 'select'; choice: ArtworkOption }
  | { operation: 'set_lock'; locked: boolean }
  | { operation: 'reset' }

interface DisplayArtwork { artwork: string | null; locked: boolean }
const automaticArtwork: DisplayArtwork = { artwork: null, locked: false }
const revisions = reactive(new Map<string, number>())
function keyOf(target: CatalogArtworkTarget) {
  return `${target.kind}:${target.id}`
}

export function artworkChoiceRevision(target: CatalogArtworkTarget) {
  return revisions.get(keyOf(target)) ?? 0
}

export function invalidateArtworkChoice(target: CatalogArtworkTarget) {
  const key = keyOf(target)
  if (!revisions.has(key) && revisions.size >= 128) {
    const oldest = revisions.keys().next().value
    if (oldest !== undefined) revisions.delete(oldest)
  }
  revisions.set(key, artworkChoiceRevision(target) + 1)
}

export async function readArtworkOverride(target: CatalogArtworkTarget, localOnly: boolean, fullSize: boolean): Promise<DisplayArtwork> {
  if (!isTauri()) return automaticArtwork
  return (await invoke<DisplayArtwork | null>('catalog_artwork_override', { target, localOnly, fullSize })) ?? automaticArtwork
}

export function readArtworkOptions(target: CatalogArtworkTarget): Promise<ArtworkAdminState> {
  return invoke('catalog_artwork_admin_read', { target })
}

export function previewArtworkOption(target: CatalogArtworkTarget, choice: ArtworkOption): Promise<string | null> {
  return invoke('catalog_artwork_admin_preview', { target, choice })
}

export function changeArtwork(target: CatalogArtworkTarget, revision: number, edit: ArtworkEdit, requestId: string): Promise<ArtworkAdminState> {
  return invoke('catalog_artwork_admin_write', { target, change: { revision, edit }, requestId })
}

export function uploadArtwork(target: CatalogArtworkTarget, revision: number, image: string, requestId: string): Promise<ArtworkAdminState> {
  return invoke('catalog_artwork_admin_upload', { target, revision, image, requestId })
}

export function resolveArtworkTarget(kind: CatalogArtworkTarget['kind'], discoveryId: string, localOnly: boolean): Promise<string | null> {
  return invoke('catalog_artwork_target', { kind, discoveryId, localOnly })
}
