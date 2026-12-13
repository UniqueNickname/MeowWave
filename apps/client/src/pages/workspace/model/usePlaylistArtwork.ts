import type { Playlist } from '../../../shared/platform'
import { onScopeDispose, shallowRef, watch } from 'vue'
import { readCatalogArtwork, readCatalogMetadata } from '../../../shared/platform/catalog'
import { readDiscoveryArtwork } from '../../../shared/platform/discovery'
import { readPreference } from '../../../shared/preferences'

const CAPACITY = 60

export function playlistCoverIds(playlist: Pick<Playlist, 'cover' | 'cover_tracks'>): string[] {
  const candidates = playlist.cover_tracks ?? []
  const selected = playlist.cover && playlist.cover !== 'auto' ? [playlist.cover] : []
  return Array.from(new Set([...selected, ...candidates])).slice(0, 50)
}

async function load(playlist: Playlist): Promise<string | null> {
  const ids = playlistCoverIds(playlist)
  if (!ids.length) return null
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

export function usePlaylistArtwork(profile: () => string, playlists: () => readonly Playlist[], legacyKey: (id: string) => string) {
  const images = shallowRef(new Map<string, { key: string; artwork: string | null }>())
  let generation = 0
  let previousProfile: string | undefined
  let active = 0
  let queue: { playlist: Playlist; key: string; generation: number }[] = []
  const pending = new Set<string>()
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
        while (next.size > CAPACITY) next.delete(next.keys().next().value!)
        images.value = next
      }).catch(() => { /* An optional cover must not block the library. */ }).finally(() => {
        active--
        if (job.generation === generation) pending.delete(job.key)
        pump()
      })
    }
  }

  watch([profile, () => [...playlists()]], ([scope, cards]) => {
    if (scope !== previousProfile) {
      previousProfile = scope
      generation++
      queue = []
      pending.clear()
      images.value = new Map()
    }
    current.clear()
    for (const playlist of cards) {
      const key = keyOf(playlist)
      current.set(playlist.id, key)
      if (!playlist.cover && readPreference(legacyKey(playlist.id))) continue
      if (!playlistCoverIds(playlist).length || images.value.get(playlist.id)?.key === key || pending.has(key)) continue
      pending.add(key)
      queue.push({ playlist, key, generation })
    }
    pump()
  }, { immediate: true })
  onScopeDispose(() => { generation++; queue = []; current.clear(); pending.clear() })

  return (id: string) => {
    const playlist = playlists().find(item => item.id === id)
    if (!playlist?.cover) {
      const legacy = readPreference(legacyKey(id))
      if (legacy) return legacy
    }
    const cached = images.value.get(id)
    return playlist && cached?.key === keyOf(playlist) ? cached.artwork : null
  }
}
