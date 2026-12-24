import type { PlaylistItem } from '../../../shared/platform'
import { collectionReadKey, collectionReads, enforceCollectionSize, walkPages } from '../../../shared/collections'
import { readPlaylistItems } from '../../../shared/platform'

export type PlaylistCollection = Awaited<ReturnType<typeof readPlaylistItems>>
interface ReadScope { signal?: AbortSignal; owner?: object; revision?: number }

export const PLAYLIST_PAGE_SIZE = 20

async function collectPlaylistPages(playlistId: string, version: number | null, initial: readonly PlaylistItem[], cursor: string | null, active: () => boolean, localOnly: boolean, scope: ReadScope = {}, desired = Infinity, expected?: PlaylistCollection) {
  let first = expected
  let remaining = cursor
  enforceCollectionSize(initial.length)
  const items = [...initial]
  const seen = new Set(items.map(item => item.id))
  if (seen.size !== items.length) throw new Error('Incomplete playlist')
  await walkPages<string | null>(cursor, async (next, signal) => {
    const revision = version ?? first?.playlist.revision ?? null
    const page = await collectionReads.read(native => readPlaylistItems(playlistId, revision, next, localOnly, native), {
      signal, key: scope.owner && collectionReadKey(scope.owner, 'playlist', scope.revision, playlistId, revision, next, localOnly),
    })
    if (revision !== null && page.playlist.revision !== revision) throw new Error('Playlist changed')
    if (first && (Boolean(page.cached) !== Boolean(first.cached) || page.playlist.item_count !== first.playlist.item_count)) throw new Error('Playlist changed')
    if (page.playlist.id !== playlistId) throw new Error('Playlist changed')
    if (localOnly && !page.cached) throw new Error('Expected local playlist page')
    enforceCollectionSize(page.playlist.item_count)
    enforceCollectionSize(items.length + page.items.length)
    first ??= page
    for (const item of page.items) {
      if (seen.has(item.id)) throw new Error('Incomplete playlist')
      seen.add(item.id)
      items.push(item)
    }
    remaining = page.next_cursor
    if (remaining !== null && (remaining === next || !page.items.length)) throw new Error('Repeated playlist cursor')
    return items.length >= desired ? null : remaining
  }, { active, signal: scope.signal, repeatedMessage: 'Repeated playlist cursor' })
  return { first, items, next_cursor: remaining }
}

function verifiedWindow(page: PlaylistCollection | undefined, items: PlaylistItem[], cursor: string | null, active: () => boolean, localOnly: boolean): PlaylistCollection {
  if (!page || !active()) throw new Error('Collection request cancelled')
  if (items.length > page.playlist.item_count || (cursor === null) !== (items.length === page.playlist.item_count)) {
    throw new Error(localOnly ? 'Incomplete local playlist' : 'Incomplete playlist')
  }
  return { ...page, items, next_cursor: cursor }
}

// Navigation needs only the requested window, while explicit collection
// actions use the same validated page walk to obtain the complete snapshot.
export async function readPlaylistWindow(playlistId: string, desired: number, active: () => boolean, localOnly = false, scope: ReadScope = {}): Promise<PlaylistCollection> {
  const { first, items, next_cursor } = await collectPlaylistPages(playlistId, null, [], null, active, localOnly, scope, desired)
  return verifiedWindow(first, items, next_cursor, active, localOnly)
}

export async function extendPlaylistWindow(snapshot: PlaylistCollection, desired: number, active: () => boolean, scope: ReadScope = {}): Promise<PlaylistCollection> {
  if (!active()) throw new Error('Collection request cancelled')
  if (snapshot.next_cursor === null || snapshot.items.length >= desired) return snapshot
  const { first, items, next_cursor } = await collectPlaylistPages(snapshot.playlist.id, snapshot.playlist.revision, snapshot.items,
    snapshot.next_cursor, active, Boolean(snapshot.cached), scope, desired, snapshot)
  return verifiedWindow(first, items, next_cursor, active, Boolean(snapshot.cached))
}

export async function readCompletePlaylistItems(playlistId: string, version: number, items: readonly PlaylistItem[], cursor: string | null, active: () => boolean = () => true, localOnly = false, scope: ReadScope = {}) {
  scope.signal?.throwIfAborted()
  enforceCollectionSize(items.length)
  if (!active()) throw new Error('Collection request cancelled')
  if (cursor === null) return [...items]
  return (await collectPlaylistPages(playlistId, version, items, cursor, active, localOnly, scope)).items
}

export function readPlaylistCollection(playlistId: string, active: () => boolean, localOnly = false, scope: ReadScope = {}): Promise<PlaylistCollection> {
  return readPlaylistWindow(playlistId, Infinity, active, localOnly, scope)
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
