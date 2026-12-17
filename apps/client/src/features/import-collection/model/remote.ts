import type { ImportItemInput, YandexTrack } from '../../../shared/platform'
import type { ImportRow } from './types'
import { spotifyReference } from './parsers'
import { stableHash } from './stable-hash'

export function requiresVerifiedImportIdentity(item: ImportItemInput): boolean {
  return !!(item.isrc || (item.provider_ref && spotifyReference(item.provider_ref)))
}

export function yandexItems(tracks: YandexTrack[], collection: string): ImportItemInput[] {
  return tracks.map((track, position) => ({
    line_id: stableHash(`${collection}\u0000${track.provider_ref}\u0000${position}`),
    title: track.title,
    artists: track.artists,
    ...(track.duration_ms ? { duration_ms: track.duration_ms } : {}),
    provider_ref: track.provider_ref,
  }))
}

export function fileImportItems(rows: ImportRow[]): ImportItemInput[] {
  return rows.filter(row => !row.pathOutsideRoot).map((row, position) => ({
    line_id: stableHash(`${row.id}\u0000${position}`),
    ...(row.title ? { title: row.title } : {}),
    artists: row.artists,
    ...(row.durationMs ? { duration_ms: row.durationMs } : {}),
    ...(row.providerRef ? { provider_ref: row.providerRef } : {}),
    ...(row.isrc ? { isrc: row.isrc } : {}),
    ...(row.versionKind ? { version_kind: row.versionKind } : {}),
  }))
}
