import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { CatalogTrack, LocalCatalogView } from '../../../shared/platform'
import type { ListeningCollection } from '../../../shared/platform/listening'
import { readCatalogPage, readPlaylistItems } from '../../../shared/platform'

import { readCollectionSnapshot, weeklyRecordings } from './collectionSnapshot'
import { recommendationTracks } from './tracks'

export async function historyPlayback(
  item: ListeningCollection,
  downloaded: ReadonlySet<string>,
  offline: boolean,
  current: () => boolean,
): Promise<PlaybackTrack[]> {
  if (item.collection) {
    const snapshot = await readCollectionSnapshot(item.collection.id, current)
    if (!snapshot || !current()) return []
    if (item.collection.kind === 'weekly_releases') {
      const tracks = await weeklyRecordings(snapshot.items, current, offline, downloaded)
      return tracks.map(recording => ({ kind: 'catalog', recording, searchUnregistered: true }))
    }
    return recommendationTracks(snapshot.items).filter(track => track.kind === 'catalog'
      && (!(offline) || downloaded.has(track.recording.id)))
  }
  const catalog: LocalCatalogView | undefined = item.kind === 'album' && item.release
    ? { kind: 'release', id: item.release.id, title: item.release.title }
    : item.kind === 'artist' && item.artist
      ? { kind: 'artist', id: item.artist.id, title: item.artist.name }
      : item.kind === 'liked' ? { kind: 'liked' } : undefined
  const tracks: CatalogTrack[] = []
  const seen = new Set<string>()
  let cursor: string | null = null
  let version: number | null = null

  do {
    if (!current()) return []
    if (cursor) {
      if (seen.has(cursor)) throw new Error('Repeated collection cursor')
      seen.add(cursor)
    }
    if (item.kind === 'playlist') {
      const page = await readPlaylistItems(item.id, version, cursor)
      if (!current()) return []
      if (version !== null && version !== page.playlist.revision) throw new Error('Playlist changed')
      version = page.playlist.revision
      for (const { recording } of page.items) {
        if (recording && (!(offline) || downloaded.has(recording.id))) tracks.push(recording)
      }
      cursor = page.next_cursor
    } else if (catalog) {
      const page = await readCatalogPage(catalog, cursor)
      if (!current()) return []
      for (const entry of page.items) {
        if (entry.kind === 'recording' && (!(offline) || downloaded.has(entry.recording.id))) tracks.push(entry.recording)
      }
      cursor = page.next_cursor
    } else {
      return []
    }
  } while (cursor)

  if (item.kind === 'album') tracks.sort((a, b) => (a.disc ?? 0) - (b.disc ?? 0) || (a.position ?? 0) - (b.position ?? 0))
  return tracks.map(recording => ({ kind: 'catalog', recording, searchUnregistered: true }))
}
