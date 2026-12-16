import type { PlaylistItem } from '../../../shared/platform'
import { walkPages } from '../../../shared/collections'
import { readPlaylistItems } from '../../../shared/platform'

export async function readCompletePlaylistItems(playlistId: string, version: number, items: readonly PlaylistItem[], cursor: string | null, active: () => boolean = () => true, localOnly = false) {
  const result = [...items]
  if (!active()) throw new Error('Collection request cancelled')
  if (cursor !== null) {
    await walkPages(cursor, async (next) => {
      const page = await (localOnly ? readPlaylistItems(playlistId, version, next, true) : readPlaylistItems(playlistId, version, next))
      if (page.playlist.revision !== version) throw new Error('Playlist changed')
      if (localOnly && !page.cached) throw new Error('Expected local playlist page')
      result.push(...page.items)
      return page.next_cursor
    }, { active, repeatedMessage: 'Repeated playlist cursor' })
  }
  return result
}

export type PlaylistCollection = Awaited<ReturnType<typeof readPlaylistItems>>

export async function readPlaylistCollection(playlistId: string, active: () => boolean, localOnly = false): Promise<PlaylistCollection> {
  if (!active()) throw new Error('Collection request cancelled')
  const page = await readPlaylistItems(playlistId, null, null, localOnly)
  if (!active()) throw new Error('Collection request cancelled')
  if (localOnly && !page.cached) throw new Error('Expected local playlist page')
  const items = await readCompletePlaylistItems(playlistId, page.playlist.revision, page.items, page.next_cursor, active, localOnly)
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
