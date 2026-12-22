import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { CatalogEntry, DiscoveryAlbum, DownloadItem } from '../../../shared/platform'
import { onScopeDispose, ref, watch } from 'vue'
import { catalogPlaybackTracks } from '../../../entities/playback-queue'
import { collectionReads, enforceCollectionSize, isCollectionLimit, walkPages } from '../../../shared/collections'
import { discoverCatalog, readCatalogPage } from '../../../shared/platform'

type ReleasePlaybackEntry = { kind: 'local'; entry: Extract<CatalogEntry, { kind: 'release' }> }
  | { kind: 'discovery'; album: DiscoveryAlbum }

export function useArtistReleasePlayback(
  identity: () => string | undefined,
  artwork: (url?: string | null) => string | undefined,
  downloads: () => DownloadItem[],
  play: (tracks: PlaybackTrack[]) => void,
  error: (limited: boolean) => void,
) {
  const busy = ref(false)
  let pending: AbortController | undefined
  function cancel() {
    pending?.abort()
    pending = undefined
    busy.value = false
  }
  watch(identity, cancel, { flush: 'sync' })
  onScopeDispose(cancel)
  async function start(entry: ReleasePlaybackEntry) {
    if (busy.value) return
    const control = new AbortController()
    pending = control
    busy.value = true
    const active = () => pending === control && !control.signal.aborted
    const tracks: PlaybackTrack[] = []
    const offline = !navigator.onLine
    try {
      if (entry.kind === 'local') {
        const view = { kind: 'release' as const, id: entry.entry.release.id, title: entry.entry.release.title }
        const saved = new Set(downloads().map(item => item.recording_id))
        await walkPages<string | null>(null, async (cursor, signal) => {
          const page = await collectionReads.read(native => readCatalogPage(view, cursor, offline, native), { signal })
          const recordings = page.items.flatMap(item => item.kind === 'recording' && (!offline || saved.has(item.recording.id)) ? [item.recording] : [])
          enforceCollectionSize(tracks.length + recordings.length)
          tracks.push(...catalogPlaybackTracks(recordings, { localOnly: offline }))
          return page.next_cursor
        }, { active, signal: control.signal })
      } else if (!offline) {
        await walkPages<number>(0, async (offset, signal) => {
          const page = await collectionReads.read(native => discoverCatalog({ scope: 'release', id: entry.album.id, offset }, false, native), { signal })
          if (page.partial) throw new Error('Incomplete release')
          enforceCollectionSize(tracks.length + page.tracks.length)
          tracks.push(...page.tracks.map(track => ({ kind: 'discovery' as const, track, artwork: artwork(track.album?.artwork) })))
          return page.next_offset
        }, { active, signal: control.signal })
      }
      if (active()) {
        if (tracks.length) play(tracks)
        else error(false)
      }
    } catch (reason) {
      if (active()) error(isCollectionLimit(reason))
    } finally {
      if (active()) cancel()
    }
  }
  return { busy, start }
}
