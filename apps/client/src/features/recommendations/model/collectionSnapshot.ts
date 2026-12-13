import type { CatalogTrack } from '../../../shared/platform'
import type { RecommendationCollection, RecommendationItem, RecommendationPage } from '../../../shared/platform/recommendations'
import { readCatalogPage } from '../../../shared/platform'
import { readRecommendationItems } from '../../../shared/platform/recommendations'

export type SnapshotKind = RecommendationCollection['kind']

export interface CollectionSnapshot {
  collection?: RecommendationCollection
  items: RecommendationItem[]
  cached: boolean
}

export async function readCollectionSnapshot(
  id: string,
  current: () => boolean,
  read: (id: string, home: boolean, cursor?: string) => Promise<RecommendationPage<RecommendationItem> & { collection?: RecommendationCollection }> = readRecommendationItems,
): Promise<CollectionSnapshot | undefined> {
  const snapshot: CollectionSnapshot = { collection: undefined, items: [], cached: false }
  const cursors = new Set<string>()
  let cursor: string | undefined
  do {
    const page = await read(id, false, cursor)
    if (!current()) return undefined
    if (page.collection && page.collection.id !== id) throw new Error('Unexpected collection')
    snapshot.collection ??= page.collection
    snapshot.items.push(...page.items)
    snapshot.cached ||= Boolean(page.cached)
    cursor = page.next_cursor
    if (page.has_more !== Boolean(cursor) || (cursor && cursors.has(cursor))) throw new Error('Invalid collection cursor')
    if (cursor) cursors.add(cursor)
  } while (cursor)
  return snapshot
}

export async function weeklyRecordings(
  items: readonly RecommendationItem[],
  current: () => boolean,
  offline: boolean,
  downloaded: ReadonlySet<string>,
): Promise<CatalogTrack[]> {
  const tracks = new Map<string, CatalogTrack>()
  const releases = new Set<string>()
  for (const { release } of items) {
    if (!release || releases.has(release.id)) continue
    releases.add(release.id)
    const releaseTracks: CatalogTrack[] = []
    const cursors = new Set<string>()
    let cursor: string | null = null
    do {
      if (!current()) return []
      const page = await readCatalogPage({ kind: 'release', id: release.id, title: release.title }, cursor)
      if (!current()) return []
      for (const item of page.items) {
        if (item.kind === 'recording' && (!(offline || page.cached) || downloaded.has(item.recording.id))) releaseTracks.push(item.recording)
      }
      cursor = page.next_cursor
      if (cursor && cursors.has(cursor)) throw new Error('Repeated release cursor')
      if (cursor) cursors.add(cursor)
    } while (cursor)
    releaseTracks.sort((a, b) => (a.disc ?? 0) - (b.disc ?? 0) || (a.position ?? 0) - (b.position ?? 0))
    for (const track of releaseTracks) {
      if (!tracks.has(track.id)) tracks.set(track.id, track)
    }
  }
  return Array.from(tracks.values())
}
