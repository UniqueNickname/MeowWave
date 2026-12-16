import type { PlaylistItem } from '../../../shared/platform'
import { walkPages } from '../../../shared/collections'
import { readPlaylistItems } from '../../../shared/platform'

export type PlaylistCollection = Awaited<ReturnType<typeof readPlaylistItems>>

async function collectPlaylistPages(playlistId: string, version: number | null, initial: readonly PlaylistItem[], cursor: string | null, active: () => boolean, localOnly: boolean) {
  let first: PlaylistCollection | undefined
  const items = [...initial]
  await walkPages<string | null>(cursor, async (next) => {
    const revision = version ?? first?.playlist.revision ?? null
    const page = localOnly || next === null
      ? await readPlaylistItems(playlistId, revision, next, localOnly)
      : await readPlaylistItems(playlistId, revision, next)
    if (revision !== null && page.playlist.revision !== revision) throw new Error('Playlist changed')
    if (first && page.cached !== first.cached) throw new Error('Playlist changed')
    if (localOnly && !page.cached) throw new Error('Expected local playlist page')
    first ??= page
    items.push(...page.items)
    return page.next_cursor
  }, { active, repeatedMessage: 'Repeated playlist cursor' })
  return { first, items }
}

export async function readCompletePlaylistItems(playlistId: string, version: number, items: readonly PlaylistItem[], cursor: string | null, active: () => boolean = () => true, localOnly = false) {
  if (!active()) throw new Error('Collection request cancelled')
  if (cursor === null) return [...items]
  return (await collectPlaylistPages(playlistId, version, items, cursor, active, localOnly)).items
}

export async function readPlaylistCollection(playlistId: string, active: () => boolean, localOnly = false): Promise<PlaylistCollection> {
  const { first: page, items } = await collectPlaylistPages(playlistId, null, [], null, active, localOnly)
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
