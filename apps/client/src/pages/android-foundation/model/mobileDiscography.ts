import type { AndroidRelease, AndroidTrack, DiscoveryResult } from '../../../shared/platform'
import { androidBrowse } from '../../../shared/platform'

export async function albumTracks(id: string, cursor: string | null, metadata: Promise<{ discovery_id?: string | null }>) {
  const local = await androidBrowse.releaseTracks(id, cursor)
  if (cursor || local.items.length || local.next_cursor) return local
  const provider = (await metadata).discovery_id
  if (!provider) return local
  const rows: AndroidTrack[] = []
  let offset = 0
  for (;;) {
    const page = await androidBrowse.albumPage(provider, offset)
    if (page.partial) throw new Error('Incomplete album page')
    for (const track of page.tracks) {
      rows.push({
        id: track.id, providerId: track.id, albumProviderId: provider, title: track.title, duration_ms: track.duration_ms, position: rows.length + 1,
        artists: [track.artist, ...(track.contributors ?? [])],
        metadata: { release_id: id, album_title: track.album?.title },
      })
    }
    if (rows.length > 25000) throw new Error('Release exceeds track list limit')
    if (page.next_offset == null) return { ...local, items: rows }
    if (page.next_offset <= offset) throw new Error('Invalid release page')
    offset = page.next_offset
  }
}

export async function resolveTrack(row: AndroidTrack) {
  if (!row.providerId) return row
  const recording = await androidBrowse.importTrack(row.providerId)
  return { ...recording, metadata: { ...row.metadata, ...recording.metadata } }
}

export async function queueAlbum(id: string, rows: AndroidTrack[]) {
  if (rows.length > 1000) throw new Error('Release exceeds playback queue limit')
  const provider = rows[0]?.albumProviderId
  if (!provider || rows.some(row => row.albumProviderId !== provider)) throw new Error('Missing album identity')
  const tracks = await androidBrowse.importAlbumRecordings(provider)
  if (tracks.length !== rows.length) throw new Error('Album changed while open')
  const recordingIds = tracks.map(track => track.id)
  return { source: 'release' as const, release_id: id, recording_ids: recordingIds }
}

export interface AlbumCard {
  id: string
  title: string
  type: string
  release_date?: string
  releaseId?: string
  providerId?: string
  primary: boolean
}

export function artistAlbums(artist: string, rows: AndroidRelease[], page?: DiscoveryResult) {
  const cards = new Map<string, AlbumCard>()
  const key = (id: string) => page?.release_card_aliases?.[id] ?? id
  for (const row of rows) {
    const id = key(row.discovery_id || row.id)
    if (!cards.has(id) || row.discovery_id === id) {
      cards.set(id, { ...row, id, releaseId: row.id, providerId: row.discovery_id ?? undefined, primary: row.artists?.some(person => person.id === artist) })
    }
  }
  if (page) {
    const root = (id: string) => page.canonical_artists?.[id] ?? id
    const artistId = root(artist)
    const primaryIds = new Set(Object.keys(page.manual_release_merge_ids ?? {}).map(key))
    for (const album of page.albums) {
      const id = key(album.id)
      const local = cards.get(id)
      cards.set(id, {
        id, title: album.title, releaseId: local?.releaseId, providerId: album.id,
        type: album.release_type?.toLowerCase() ?? local?.type ?? 'other',
        release_date: album.release_date ?? local?.release_date,
        primary: Boolean(local?.primary || primaryIds.has(id) || (album.artist && root(album.artist.id) === artistId)),
      })
    }
  }
  return [...cards.values()].sort((a,b) => (b.release_date ?? '').localeCompare(a.release_date ?? ''))
}
