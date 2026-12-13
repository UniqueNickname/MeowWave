import type { Playlist } from '../../../shared/platform'
import { onScopeDispose, shallowRef, watch } from 'vue'
import { readCatalogArtwork, readCatalogMetadata } from '../../../shared/platform/catalog'
import { readDiscoveryArtwork } from '../../../shared/platform/discovery'

const CAPACITY = 60

export function playlistCoverIds(playlist: Pick<Playlist, 'cover' | 'cover_tracks'>): string[] {
  const candidates = playlist.cover_tracks ?? []
  const selected = playlist.cover && playlist.cover !== 'auto' ? [playlist.cover] : []
  return Array.from(new Set([...selected, ...candidates])).slice(0, 50)
}

async function load(playlist: Playlist): Promise<string | null> {
  const ids = playlistCoverIds(playlist)
  if (!ids.length) return null
  // Prefer the selected or first locally available cover without waiting for metadata.
  const first = await readCatalogArtwork('recording', ids[0]!).catch(() => null)
  if (first) return first
  const metadata = await readCatalogMetadata(ids).catch(() => ({} as Awaited<ReturnType<typeof readCatalogMetadata>>))
  for (const id of ids) {
    const track = metadata?.[id]
    const local = await readCatalogArtwork('recording', track?.id ?? id).catch(() => null)
    const url = track?.metadata?.artwork_url
    const artwork = local ?? (url ? await readDiscoveryArtwork(url).catch(() => null) : null)
    if (artwork) return artwork
  }
  return null
}

export function usePlaylistArtwork(profile: () => string, playlists: () => readonly Playlist[]) {
  const images = shallowRef(new Map<string, { key: string; artwork: string | null }>())
  let generation = 0
  let previousProfile: string | undefined
  let active = 0
  let queue: { playlist: Playlist; key: string; generation: number }[] = []
  const pending = new Set<string>()
  const retryAfter = new Map<string, number>()
  const keyOf = (playlist: Playlist) => JSON.stringify([profile(), playlist.id, playlist.cover, playlistCoverIds(playlist)])
  const current = new Map<string, string>()

  function pump() {
    while (active < 3 && queue.length) {
      const job = queue.shift()!
      if (job.generation !== generation || current.get(job.playlist.id) !== job.key) {
        pending.delete(job.key)
        continue
      }
      active++
      void load(job.playlist).then((artwork) => {
        if (job.generation !== generation || current.get(job.playlist.id) !== job.key) return
        const next = new Map(images.value)
        next.delete(job.playlist.id)
        next.set(job.playlist.id, { key: job.key, artwork })
        if (artwork) retryAfter.delete(job.key)
        else retryAfter.set(job.key, Date.now() + 15_000)
        while (next.size > CAPACITY) next.delete(next.keys().next().value!)
        images.value = next
      }).catch(() => { /* An optional cover must not block the library. */ }).finally(() => {
        active--
        if (job.generation === generation) pending.delete(job.key)
        pump()
      })
    }
  }

  function schedule(scope: string, cards: readonly Playlist[]) {
    if (scope !== previousProfile) {
      previousProfile = scope
      generation++
      queue = []
      pending.clear()
      retryAfter.clear()
      images.value = new Map()
    }
    current.clear()
    for (const playlist of cards) {
      const key = keyOf(playlist)
      current.set(playlist.id, key)
      const cached = images.value.get(playlist.id)
      if (!playlistCoverIds(playlist).length || (cached?.key === key && cached.artwork) || pending.has(key) || (retryAfter.get(key) ?? 0) > Date.now()) continue
      pending.add(key)
      queue.push({ playlist, key, generation })
    }
    pump()
  }
  watch([profile, () => [...playlists()]], ([scope, cards]) => schedule(scope, cards), { immediate: true })
  const retry = setInterval(() => schedule(profile(), playlists()), 15_000)
  onScopeDispose(() => { clearInterval(retry); generation++; queue = []; current.clear(); pending.clear(); retryAfter.clear() })

  return (id: string) => {
    const playlist = playlists().find(item => item.id === id)
    const cached = images.value.get(id)
    return playlist && cached?.key === keyOf(playlist) ? cached.artwork : null
  }
}
