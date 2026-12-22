import type { CatalogEntry, CatalogTrack, CatalogView, DiscoveryResult, DownloadItem } from '../../../shared/platform'
import { computed } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { useTrackMetadataStore } from '../../../entities/catalog-entry'
import { downloadDiscoveryId } from '../../../entities/playback-queue'
import { releaseCardKey } from '../../../features/discover-music'

type TrackEntry = Extract<CatalogEntry, { kind: 'recording' }>
type ReleaseEntry = Extract<CatalogEntry, { kind: 'release' }>
export interface ArtistDownloadRow {
  item: DownloadItem
  entry: TrackEntry
  albumArtwork: { releaseId?: string; url?: string }
}

export function artistDownloadRows(
  page: CatalogView,
  discovery: DiscoveryResult | undefined,
  tracks: TrackEntry[],
  files: DownloadItem[],
  releases: ReleaseEntry[] = [],
  resolveTrack: (track: CatalogTrack) => CatalogTrack = track => track,
): ArtistDownloadRow[] {
  if (page.kind !== 'artist' && (page.kind !== 'discovery' || page.scope !== 'artist')) return []
  const canonical = discovery?.canonical_artists ?? {}
  const root = canonical[page.id] ?? page.id
  const includes = (id?: string | null) => !!id && (canonical[id] ?? id) === root
  const local = new Map((page.kind === 'artist' ? tracks : []).map(entry => [entry.recording.id, entry]))
  const sourceTracks = new Map((discovery?.tracks ?? []).filter(track =>
    [track.artist, ...(track.contributors ?? [])].some(artist => includes(artist.id)),
  ).map(track => [track.id, track]))
  const aliases = discovery?.release_card_aliases ?? {}
  const albums = new Map((discovery?.albums ?? []).map(album => [album.id, album]))
  const localReleases = new Map(releases.map(({ release }) => [release.id, release]))
  const providerReleases = new Map(releases.flatMap(({ release }) =>
    release.discovery_id ? [[release.discovery_id, release] as const] : [],
  ))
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
    // Only exact recording/release links and verified discography aliases
    // can supply artwork. Never match albums just by their displayed title.
    const sourceAlbum = sourceId ? sourceTracks.get(sourceId)?.album : undefined
    const metadata = resolveTrack((entry ?? fallback).recording).metadata
    const rawAlbumId = metadata?.discovery_album_id ?? item.discovery_album_id ?? sourceAlbum?.id
    const release = (metadata?.release_id ? localReleases.get(metadata.release_id) : undefined)
      ?? (rawAlbumId ? providerReleases.get(rawAlbumId) : undefined)
    const albumId = rawAlbumId ?? release?.discovery_id
    const representative = albumId ? albums.get(releaseCardKey(albumId, aliases)) : undefined
    const exact = albumId ? albums.get(albumId) : undefined
    const albumArtwork = {
      releaseId: metadata?.release_id ?? release?.id,
      url: representative?.artwork ?? exact?.artwork ?? release?.discovery_artwork
        ?? (sourceAlbum?.id === albumId ? sourceAlbum?.artwork ?? undefined : undefined),
    }
    return [{ item, entry: entry ?? fallback, albumArtwork }]
  }).sort((a, b) => (b.item.saved_at ?? 0) - (a.item.saved_at ?? 0) || a.item.recording_id.localeCompare(b.item.recording_id))
}

export function useArtistDownloadCollection(
  view: () => CatalogView,
  discovery: () => DiscoveryResult | undefined,
  tracks: () => TrackEntry[],
  files: () => DownloadItem[] | undefined,
  releases: () => ReleaseEntry[],
) {
  const route = useRoute()
  const router = useRouter()
  const metadata = useTrackMetadataStore()
  const rows = computed(() => artistDownloadRows(view(), discovery(), tracks(), files() ?? [], releases(), metadata?.resolve))
  const open = computed(() => (route.name === 'artist' || route.name === 'discovery-artist') && route.query.artistDownloads === '1')
  function show() {
    if (!rows.value.length) return
    void router.push({ query: { ...route.query, artistDownloads: '1' } })
  }
  return { rows, open, show }
}
