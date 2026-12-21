import type { CatalogEntry, CatalogView, DiscoveryResult, DownloadItem } from '../../../shared/platform'
import { computed } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { downloadDiscoveryId } from '../../../entities/playback-queue'

type TrackEntry = Extract<CatalogEntry, { kind: 'recording' }>
export interface ArtistDownloadRow { item: DownloadItem; entry: TrackEntry }

export function artistDownloadRows(
  page: CatalogView,
  discovery: DiscoveryResult | undefined,
  tracks: TrackEntry[],
  files: DownloadItem[],
): ArtistDownloadRow[] {
  if (page.kind !== 'artist' && (page.kind !== 'discovery' || page.scope !== 'artist')) return []
  const canonical = discovery?.canonical_artists ?? {}
  const root = canonical[page.id] ?? page.id
  const includes = (id?: string | null) => !!id && (canonical[id] ?? id) === root
  const local = new Map((page.kind === 'artist' ? tracks : []).map(entry => [entry.recording.id, entry]))
  const sourceTracks = new Set((discovery?.tracks ?? []).filter(track =>
    [track.artist, ...(track.contributors ?? [])].some(artist => includes(artist.id)),
  ).map(track => track.id))
  const seen = new Set<string>()
  return files.flatMap((item) => {
    const entry = local.get(item.recording_id)
    const sourceId = downloadDiscoveryId(item)
    if (seen.has(item.recording_id) || (!entry && !includes(item.discovery_artist_id) && !(sourceId && sourceTracks.has(sourceId)))) return []
    seen.add(item.recording_id)
    const fallback: TrackEntry = {
      kind: 'recording',
      recording: {
        id: item.recording_id, title: item.title, artists: [], duration_ms: item.duration_ms, version_kind: 'unknown',
        metadata: {
          revision: 0, status: 'provider', artist_label: item.artist ?? undefined, album_title: item.album ?? undefined,
          discovery_album_id: item.discovery_album_id ?? undefined, discovery_id: sourceId ?? undefined,
          discovery_artist_id: item.discovery_artist_id ?? undefined,
        },
      },
    }
    return [{ item, entry: entry ?? fallback }]
  }).sort((a, b) => (b.item.saved_at ?? 0) - (a.item.saved_at ?? 0) || a.item.recording_id.localeCompare(b.item.recording_id))
}

export function useArtistDownloadCollection(
  view: () => CatalogView,
  discovery: () => DiscoveryResult | undefined,
  tracks: () => TrackEntry[],
  files: () => DownloadItem[] | undefined,
) {
  const route = useRoute()
  const router = useRouter()
  const rows = computed(() => artistDownloadRows(view(), discovery(), tracks(), files() ?? []))
  const open = computed(() => (route.name === 'artist' || route.name === 'discovery-artist') && route.query.artistDownloads === '1')
  function show() {
    if (!rows.value.length) return
    void router.push({ query: { ...route.query, artistDownloads: '1' } })
  }
  return { rows, open, show }
}
