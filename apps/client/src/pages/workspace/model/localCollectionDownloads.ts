import type { CatalogEntry, CatalogView, DownloadItem } from '../../../shared/platform'

type RecordingEntry = Extract<CatalogEntry, { kind: 'recording' }>

// The native inventory lists verified managed files in the current profile.
// Use exact release/track IDs, not matching names or guessed artist IDs.
export function localCollectionDownloads(view: CatalogView, items: DownloadItem[], membership?: string[][]): RecordingEntry[] {
  const identities = new Map<string, DownloadItem>()
  for (const item of items) {
    for (const key of [`catalog:${item.recording_id}`, ...(item.identity_keys ?? []),
      ...(item.discovery_track_id ? [`discovery:${item.discovery_track_id}`] : [])]) {
      identities.set(key, item)
    }
  }
  const known = membership?.flatMap(keys => {
    const item = keys.map(key => identities.get(key)).find(Boolean)
    return item ? [item] : []
  }) ?? []
  const associated = items.filter(item => view.kind === 'release'
    ? item.artwork_key === view.id
    : view.kind === 'discovery' && (view.scope === 'release'
      ? item.discovery_album_id === view.id || Boolean(view.catalogId && item.artwork_key === view.catalogId)
      : item.discovery_artist_id === view.id))
  const unique = new Map([...known, ...associated].map(item => [item.recording_id, item]))
  return Array.from(unique.values(), item => ({
    kind: 'recording' as const,
    recording: {
      id: item.recording_id,
      title: item.title,
      duration_ms: item.duration_ms,
      version_kind: item.version_kind ?? 'unknown',
      artists: [],
      metadata: {
        revision: 0,
        status: 'incomplete' as const,
        artist_label: item.artist ?? undefined,
        album_title: item.album ?? undefined,
        discovery_id: item.discovery_track_id ?? undefined,
        discovery_artist_id: item.discovery_artist_id ?? undefined,
        discovery_album_id: item.discovery_album_id ?? undefined,
        artwork_url: item.artwork_key?.startsWith('https://') ? item.artwork_key : undefined,
      },
    },
  }))
}
