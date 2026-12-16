import type { DiscoveryResult, Playlist } from '../../../shared/platform'
import type { PlaylistCollection } from './playlistCollection'
import { computed, ref, shallowRef, watch } from 'vue'
import { readPreference, writePreference } from '../../../shared/preferences'
import { usePlaylistArtwork } from './usePlaylistArtwork'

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
  const playlistSnapshots = shallowRef(new Map<string, PlaylistCollection>())
  const discoverySnapshots = shallowRef(new Map<string, DiscoveryResult>())
  watch(options.profile, () => {
    playlistSnapshots.value = new Map()
    discoverySnapshots.value = new Map()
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
    libraryPlaylistArtwork, playlistArtwork, albumChanged, artistChanged,
  }
}
