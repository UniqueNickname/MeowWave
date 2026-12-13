import type { Messages } from '../../../shared/i18n'
import type { CatalogTrack, Playlist } from '../../../shared/platform'
import { ref } from 'vue'
import { insertPlaylistTrack, readPlaylistItems, requiresProfileRefresh } from '../../../shared/platform'

export function useWorkspacePlaylistPicker(options: {
  choices: () => readonly Playlist[]
  cachedPlaylists: () => boolean
  cachedCatalog: () => boolean
  update: (playlist: Playlist) => void
  open: (playlist: Playlist) => void
  onExpired: () => void
}) {
  const pendingTrack = ref<CatalogTrack>()
  const targetPlaylist = ref('')
  const adding = ref(false)
  const addError = ref<keyof Messages>()
  let pendingInsert: { playlist: Playlist; trackId: string; itemId: string; operationId: string; cached: boolean } | undefined

  function pickPlaylist(track: CatalogTrack) {
    pendingTrack.value = track
    targetPlaylist.value = ''
    addError.value = undefined
  }

  function closePlaylistPicker() {
    pendingTrack.value = undefined
    targetPlaylist.value = ''
    addError.value = undefined
  }

  async function addToPlaylist() {
    const playlist = options.choices().find((choice) => choice.id === targetPlaylist.value)
    const track = pendingTrack.value
    if (!playlist || !track || adding.value) return
    if (pendingInsert?.playlist.id !== playlist.id || pendingInsert.trackId !== track.id) {
      if (options.cachedPlaylists() && !options.cachedCatalog()) return
      pendingInsert = { playlist, trackId: track.id, itemId: crypto.randomUUID(), operationId: crypto.randomUUID(), cached: options.cachedPlaylists() }
    }
    adding.value = true
    addError.value = undefined
    try {
      const updated = await insertPlaylistTrack(playlist.id, pendingInsert.operationId, {
        action: 'insert', item_id: pendingInsert.itemId, recording_id: track.id, base_version: pendingInsert.playlist.revision,
      }, pendingInsert.cached)
      options.update(updated)
      pendingInsert = undefined
      closePlaylistPicker()
      options.open(updated)
    } catch (reason) {
      if (reason === 'SYNC_CONFLICT') {
        pendingInsert = undefined
        addError.value = 'playlistChanged'
        try {
          const page = await readPlaylistItems(playlist.id, null, null)
          options.update(page.playlist)
        } catch {
          addError.value = 'playlistLoadError'
        }
      } else {
        addError.value = 'playlistAddError'
        if (requiresProfileRefresh(reason)) options.onExpired()
      }
    } finally {
      adding.value = false
    }
  }

  return { pendingTrack, targetPlaylist, adding, addError, pickPlaylist, closePlaylistPicker, addToPlaylist }
}
