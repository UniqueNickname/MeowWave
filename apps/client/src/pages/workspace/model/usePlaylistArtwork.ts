import type { Playlist } from '../../../shared/platform'
import { onScopeDispose, shallowRef, watch } from 'vue'
import { readCatalogArtwork, readCatalogMetadata } from '../../../shared/platform/catalog'
import { readDiscoveryArtwork } from '../../../shared/platform/discovery'
import { readPreference } from '../../../shared/preferences'

const SIZE = 256
const CAPACITY = 60

export function playlistCoverIds(playlist: Pick<Playlist, 'cover' | 'cover_tracks'>): string[] {
  return playlist.cover && playlist.cover !== 'auto'
    ? [playlist.cover]
    : Array.from(new Set(playlist.cover_tracks ?? [])).slice(0, 4)
}

async function compose(artwork: string[]): Promise<string | null> {
  const sources = Array.from(new Set(artwork))
  if (sources.length < 2) return sources[0] ?? null
  try {
    const images = await Promise.all(sources.map(async (src) => {
      const image = new Image()
      image.src = src
      await image.decode()
      return image
    }))
    const canvas = document.createElement('canvas')
    canvas.width = SIZE
    canvas.height = SIZE
    const context = canvas.getContext('2d')
    if (!context) return sources[0] ?? null
    const half = SIZE / 2
    for (const [index, image] of images.entries()) {
      const wide = images.length === 2 || (images.length === 3 && index === 0)
      const x = images.length === 3 ? (index ? half : 0) : (index % 2) * half
      const y = images.length === 3 ? (index === 2 ? half : 0) : Math.floor(index / 2) * half
      const width = half
      const height = wide ? SIZE : half
      const scale = Math.max(width / image.naturalWidth, height / image.naturalHeight)
      const sw = width / scale
      const sh = height / scale
      context.drawImage(image, (image.naturalWidth - sw) / 2, (image.naturalHeight - sh) / 2, sw, sh, x, y, width, height)
    }
    return canvas.toDataURL('image/webp', 0.85)
  } catch {
    return sources[0] ?? null
  }
}

async function load(playlist: Playlist): Promise<string | null> {
  const ids = playlistCoverIds(playlist)
  if (!ids.length) return null
  const metadata = await readCatalogMetadata(ids).catch(() => ({} as Awaited<ReturnType<typeof readCatalogMetadata>>))
  const artwork = await Promise.all(ids.map(async (id) => {
    const track = metadata?.[id]
    const local = await readCatalogArtwork('recording', track?.id ?? id).catch(() => null)
    const url = track?.metadata?.artwork_url
    return local ?? (url ? await readDiscoveryArtwork(url).catch(() => null) : null)
  }))
  return compose(artwork.filter((image): image is string => Boolean(image)))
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
