import type { ImportItemInput, SpotifySnapshot, YandexTrack } from '../../../shared/platform'
import type { ImportRow } from './types'
import { stableHash } from './stable-hash'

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
    title: row.title,
    artists: row.artists,
    ...(row.durationMs ? { duration_ms: row.durationMs } : {}),
    ...(row.providerRef ? { provider_ref: row.providerRef } : {}),
  }))
}

export function spotifyItems(snapshot: SpotifySnapshot): { items: ImportItemInput[]; sourceAlbums: Record<string, string> } {
  const items = snapshot.tracks.map((track, position) => ({
    line_id: stableHash(`spotify:${snapshot.id}\u0000${track.provider_ref}\u0000${position}`),
    title: track.title,
    artists: track.artists,
    ...(track.duration_ms ? { duration_ms: track.duration_ms } : {}),
    provider_ref: track.provider_ref,
  }))
  const sourceAlbums = Object.fromEntries(items.flatMap((item, index) => {
    const album = snapshot.tracks[index]?.album
    return album ? [[item.line_id, album]] : []
  }))
  return { items, sourceAlbums }
}
