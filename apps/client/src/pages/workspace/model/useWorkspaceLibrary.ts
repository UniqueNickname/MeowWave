import type { DiscoveryResult, Playlist } from '../../../shared/platform'
import type { PlaylistCollection } from './playlistCollection'
import { computed, ref, shallowRef, watch } from 'vue'
import { CollectionCache, collectionWeight } from '../../../shared/collections'
import { readPreference, writePreference } from '../../../shared/preferences'
import { playlistCoverIds, usePlaylistArtwork } from './usePlaylistArtwork'

interface Options {
  profile: () => string
  artworkProfile: () => string
  selectedPlaylist: () => Playlist | undefined
  playlists: () => Playlist[]
  updateLibrary: () => Promise<void>
}

export function useWorkspaceLibrary(options: Options) {
  const preference = 'meowwave.library-compact'
  const libraryCompact = ref(readPreference(preference) !== 'false')
  const artistRevision = ref(0)
  const albumRevision = ref(0)
  const playlistsCache = () => new CollectionCache<string, PlaylistCollection>(value => collectionWeight(value, value.items.length))
  const discoveryCache = () => new CollectionCache<string, DiscoveryResult>(value =>
    collectionWeight(value, value.artists.length + value.albums.length + value.tracks.length))
  const playlistSnapshots = shallowRef(playlistsCache())
  const discoverySnapshots = shallowRef(discoveryCache())
  watch(options.profile, () => {
    playlistSnapshots.value = playlistsCache()
    discoverySnapshots.value = discoveryCache()
  }, { flush: 'sync' })
  watch(libraryCompact, compact => writePreference(preference, String(compact)))

  const coverCards = computed(() => {
    const selected = options.selectedPlaylist()
    return selected ? [selected, ...options.playlists().filter(item => item.id !== selected.id)] : options.playlists()
  })
  const libraryPlaylistArtwork = usePlaylistArtwork(options.artworkProfile, () => coverCards.value)
  const playlistArtwork = computed(() => {
    const id = options.selectedPlaylist()?.id
    return id ? libraryPlaylistArtwork(id) : null
  })
  const playlistBackground = computed(() => {
    const selected = options.selectedPlaylist()
    if (!selected) return {}
    const artwork = playlistArtwork.value
    // List, local snapshot and refreshed playlist cards can expose different
    // fallback lists. Keep the selected collection's identity stable across
    // these reads; an explicit cover change intentionally changes the scope.
    return {
      collectionKey: JSON.stringify(['playlist', selected.id, selected.cover || 'auto']),
      collectionArtwork: artwork,
      collectionArtworkPending: !artwork && (selected.revision === 0 || playlistCoverIds(selected).length > 0),
    }
  })

  function albumChanged() {
    albumRevision.value++
    void options.updateLibrary().catch(() => {})
  }

  function artistChanged() {
    artistRevision.value++
    void options.updateLibrary().catch(() => {})
  }

  return {
    libraryCompact, artistRevision, albumRevision, playlistSnapshots, discoverySnapshots,
    libraryPlaylistArtwork, playlistArtwork, playlistBackground, albumChanged, artistChanged,
  }
}
