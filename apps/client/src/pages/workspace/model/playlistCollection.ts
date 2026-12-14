import type { PlaylistItem } from '../../../shared/platform'
import { readPlaylistItems } from '../../../shared/platform'

export async function readCompletePlaylistItems(playlistId: string, version: number, items: readonly PlaylistItem[], cursor: string | null, active: () => boolean = () => true, localOnly = false) {
  const result = [...items]
  const seen = new Set<string>()
  let next = cursor
  while (next && active()) {
    if (seen.has(next)) throw new Error('Repeated playlist cursor')
    seen.add(next)
    const page = await (localOnly ? readPlaylistItems(playlistId, version, next, true) : readPlaylistItems(playlistId, version, next))
    if (page.playlist.revision !== version) throw new Error('Playlist changed')
    result.push(...page.items)
    next = page.next_cursor
  }
  return result
}

export type PlaylistCollection = Awaited<ReturnType<typeof readPlaylistItems>>

export async function readPlaylistCollection(playlistId: string, active: () => boolean, localOnly = false): Promise<PlaylistCollection> {
  const page = await readPlaylistItems(playlistId, null, null, localOnly)
  if (localOnly && !page.cached) throw new Error('Expected local playlist page')
  const items = await readCompletePlaylistItems(playlistId, page.playlist.revision, page.items, page.next_cursor, active, localOnly)
  if (localOnly && items.length !== page.playlist.item_count) throw new Error('Incomplete local playlist')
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
