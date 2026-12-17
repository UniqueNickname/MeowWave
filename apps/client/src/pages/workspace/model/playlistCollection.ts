import type { PlaylistItem } from '../../../shared/platform'
import { collectionReadKey, collectionReads, enforceCollectionSize, walkPages } from '../../../shared/collections'
import { readPlaylistItems } from '../../../shared/platform'

export type PlaylistCollection = Awaited<ReturnType<typeof readPlaylistItems>>
interface ReadScope { signal?: AbortSignal; owner?: object; revision?: number }

async function collectPlaylistPages(playlistId: string, version: number | null, initial: readonly PlaylistItem[], cursor: string | null, active: () => boolean, localOnly: boolean, scope: ReadScope = {}) {
  let first: PlaylistCollection | undefined
  enforceCollectionSize(initial.length)
  const items = [...initial]
  await walkPages<string | null>(cursor, async (next, signal) => {
    const revision = version ?? first?.playlist.revision ?? null
    const page = await collectionReads.read(native => readPlaylistItems(playlistId, revision, next, localOnly, native), {
      signal, key: scope.owner && collectionReadKey(scope.owner, 'playlist', scope.revision, playlistId, revision, next, localOnly),
    })
    if (revision !== null && page.playlist.revision !== revision) throw new Error('Playlist changed')
    if (first && page.cached !== first.cached) throw new Error('Playlist changed')
    if (localOnly && !page.cached) throw new Error('Expected local playlist page')
    enforceCollectionSize(page.playlist.item_count)
    enforceCollectionSize(items.length + page.items.length)
    first ??= page
    items.push(...page.items)
    return page.next_cursor
  }, { active, signal: scope.signal, repeatedMessage: 'Repeated playlist cursor' })
  return { first, items }
}

export async function readCompletePlaylistItems(playlistId: string, version: number, items: readonly PlaylistItem[], cursor: string | null, active: () => boolean = () => true, localOnly = false, scope: ReadScope = {}) {
  scope.signal?.throwIfAborted()
  enforceCollectionSize(items.length)
  if (!active()) throw new Error('Collection request cancelled')
  if (cursor === null) return [...items]
  return (await collectPlaylistPages(playlistId, version, items, cursor, active, localOnly, scope)).items
}

export async function readPlaylistCollection(playlistId: string, active: () => boolean, localOnly = false, scope: ReadScope = {}): Promise<PlaylistCollection> {
  const { first: page, items } = await collectPlaylistPages(playlistId, null, [], null, active, localOnly, scope)
  if (!page || !active()) throw new Error('Collection request cancelled')
  if (items.length !== page.playlist.item_count || new Set(items.map(item => item.id)).size !== items.length) {
    throw new Error(localOnly ? 'Incomplete local playlist' : 'Incomplete playlist')
  }
  return { ...page, items, next_cursor: null }
}

export function playlistDuration(items: readonly PlaylistItem[], expectedCount: number): number | undefined {
  if (items.length !== expectedCount || items.some(item => item.recording?.duration_ms == null)) return undefined
  return items.reduce((sum, item) => sum + (item.recording?.duration_ms ?? 0), 0)
}

export function playlistPlayback(items: readonly PlaylistItem[], selectedId: string) {
  const playable = items.flatMap(item => item.recording ? [{ id: item.id, recording: item.recording }] : [])
  const index = playable.findIndex(item => item.id === selectedId)
  if (index < 0) return undefined
  return { tracks: playable.map(item => ({ kind: 'catalog' as const, recording: item.recording })), index }
}
