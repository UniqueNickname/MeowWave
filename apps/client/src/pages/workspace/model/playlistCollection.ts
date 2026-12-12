import type { PlaylistItem } from '../../../shared/platform'
import { readPlaylistItems } from '../../../shared/platform'

export async function readCompletePlaylistItems(playlistId: string, version: number, items: readonly PlaylistItem[], cursor: string | null) {
  const result = [...items]
  const seen = new Set<string>()
  let next = cursor
  while (next) {
    if (seen.has(next)) throw new Error('Repeated playlist cursor')
    seen.add(next)
    const page = await readPlaylistItems(playlistId, version, next)
    if (page.playlist.revision !== version) throw new Error('Playlist changed')
    result.push(...page.items)
    next = page.next_cursor
  }
  return result
}

export function playlistDuration(items: readonly PlaylistItem[], expectedCount: number): number | undefined {
  if (items.length !== expectedCount || items.some(item => item.recording?.duration_ms == null)) return undefined
  return items.reduce((sum, item) => sum + (item.recording?.duration_ms ?? 0), 0)
}
