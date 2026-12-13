import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { LyricsQuery } from '../../../features/lyrics'
import type { AudioSnapshot, CatalogTrack, DownloadItem } from '../../../shared/platform'

const topicSuffix = / - Topic$/i

/** Use track metadata before source/uploader hints; never invent a recording ID. */
export function buildLyricsQuery(
  snapshot?: AudioSnapshot,
  recording?: CatalogTrack,
  entry?: PlaybackTrack,
  saved?: DownloadItem,
): LyricsQuery | undefined {
  if (!snapshot?.title) return undefined
  const discovery = entry?.kind === 'discovery' ? entry.track : undefined
  const external = entry?.kind === 'external' ? entry.track : undefined
  const catalog = recording ?? (entry?.kind === 'catalog' ? entry.recording : undefined)
  const title = (discovery?.title ?? catalog?.title ?? saved?.title ?? external?.title ?? snapshot.title).trim()
  const artist = (discovery?.artist.name || catalog?.artists.map(item => item.name).join(', ')
    || catalog?.metadata?.artist_label || saved?.artist || external?.artists?.join(', ')
    || external?.channel?.replace(topicSuffix, '') || '').trim()
  const album = (discovery?.album?.title || catalog?.metadata?.album_title
    || (entry?.kind === 'catalog' ? entry.album : undefined) || saved?.album)?.trim()
  const duration = discovery?.duration_ms ?? catalog?.duration_ms ?? saved?.duration_ms ?? external?.duration_ms ?? snapshot.duration_ms
  if (!title || !artist || !duration || duration <= 0) return undefined
  const id = catalog?.id ?? saved?.recording_id
  return {
    ...(id ? { recording_id: id } : {}),
    title,
    artist,
    ...(album ? { album } : {}),
    duration_ms: duration,
    ...(catalog?.version_kind ? { version_kind: catalog.version_kind } : {}),
  }
}
