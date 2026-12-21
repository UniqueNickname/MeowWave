import { isTauri } from '@tauri-apps/api/core'
import { reactive } from 'vue'
import { readDiscoveryArtwork } from './discovery'
import { invoke } from './invoke'

export interface CatalogArtworkTarget {
  kind: 'artist' | 'release' | 'recording'
  id: string
}

export type ArtworkOption = 'caa_edition' | 'caa_group' | 'deezer_edition' | 'deezer_artist' | 'bandcamp_artist' | 'monochrome_artist' | 'netease_artist'
export interface ArtworkPreviewOption {
  choice: ArtworkOption
  variant: 'thumbnail'
  max_pixels: number
  preview_url?: string
}

export interface ArtworkAdminState {
  revision: number
  locked: boolean
  selected: ArtworkOption | 'upload' | null
  options: ArtworkPreviewOption[]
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

async function decodedArtwork(url: string | null) {
  if (!url) return null
  const image = new Image()
  image.src = url
  try {
    await image.decode()
    return url
  }
  catch {
    return null
  }
}

async function providerArtworkPreview(target: CatalogArtworkTarget, choice: ArtworkOption | 'automatic') {
  const preview = await invoke<string | null>('catalog_artwork_admin_preview', { target, choice }).catch(() => null)
  return decodedArtwork(preview)
}

export function previewAutomaticArtistArtwork(target: CatalogArtworkTarget) {
  return target.kind === 'artist' ? providerArtworkPreview(target, 'automatic') : Promise.resolve(null)
}

export async function previewArtworkOption(target: CatalogArtworkTarget, option: ArtworkPreviewOption): Promise<string | null> {
  const url = option.preview_url
  const cached = url ? await readDiscoveryArtwork(url, true).catch(() => null) : null
  if (cached && await decodedArtwork(cached)) return cached

  const preview = await providerArtworkPreview(target, option.choice)
  if (preview) return preview

  return url ? decodedArtwork(await readDiscoveryArtwork(url).catch(() => null)) : null
}

export function changeArtwork(target: CatalogArtworkTarget, revision: number, edit: ArtworkEdit, requestId: string): Promise<ArtworkAdminState> {
  return invoke('catalog_artwork_admin_write', { target, change: { revision, edit }, requestId })
}

export function uploadArtwork(target: CatalogArtworkTarget, revision: number, image: string, requestId: string): Promise<ArtworkAdminState> {
  return invoke('catalog_artwork_admin_upload', { target, revision, image, requestId })
}

export function resolveArtworkTarget(kind: Exclude<CatalogArtworkTarget['kind'], 'recording'>, discoveryId: string, localOnly: boolean): Promise<string | null> {
  return invoke('catalog_artwork_target', { kind, discoveryId, localOnly })
}


export const artworkFileLimit = 8 * 1024 * 1024

export function readArtworkUpload(file: File) {
  return new Promise<string>((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => {
      if (typeof reader.result !== 'string') reject(new Error('Invalid image'))
      else resolve(reader.result.slice(reader.result.indexOf(',') + 1))
    }
    reader.onerror = () => reject(new Error('Invalid image'))
    reader.readAsDataURL(file)
  })
}
