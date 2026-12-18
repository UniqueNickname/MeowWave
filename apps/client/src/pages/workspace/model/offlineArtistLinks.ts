import type { DiscoveryDestination } from '../../../shared/platform'

const SPOTIFY_ARTIST_ID = /^[A-Z0-9]{22}$/i

function key(profile: string, artist: DiscoveryDestination): string | undefined {
  return profile && artist.scope === 'artist' && artist.id
    ? `meowwave.offline-artist.v1:${JSON.stringify([profile, 'deezer', artist.id])}`
    : undefined
}

export function readOfflineArtistLink(profile: string, artist: DiscoveryDestination): string | undefined {
  const storageKey = key(profile, artist)
  if (!storageKey) return
  try {
    const id = localStorage.getItem(storageKey)
    return id && SPOTIFY_ARTIST_ID.test(id) ? id : undefined
  } catch {
    return undefined
  }
}

export function writeOfflineArtistLink(profile: string, artist: DiscoveryDestination, id?: string): boolean {
  const storageKey = key(profile, artist)
  if (!storageKey || (id && !SPOTIFY_ARTIST_ID.test(id))) return false
  try {
    if (id) localStorage.setItem(storageKey, id)
    else localStorage.removeItem(storageKey)
    return true
  } catch {
    return false
  }
}
