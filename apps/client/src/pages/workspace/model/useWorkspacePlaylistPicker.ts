import type { Messages } from '../../../shared/i18n'
import type { CatalogTrack, DiscoveryTrack, Playlist } from '../../../shared/platform'
import { onScopeDispose, ref } from 'vue'
import { insertPlaylistTrack, readPlaylistItems, requiresProfileRefresh } from '../../../shared/platform'
import { readDiscoveryRecording, readPlayerRecording } from '../../../shared/platform/catalog'
import { importDiscoveryRecording } from '../../../shared/platform/discovery'

export function useWorkspacePlaylistPicker(options: {
  choices: () => readonly Playlist[]
  cachedPlaylists: () => boolean
  cachedCatalog: () => boolean
  update: (playlist: Playlist) => void
  open: (playlist: Playlist) => void
  onExpired: () => void
}) {
  const pendingTrack = ref<CatalogTrack | DiscoveryTrack>()
  let savedRecordingId: string | undefined
  let disposed = false
  onScopeDispose(() => { disposed = true })
  const targetPlaylist = ref('')
  const adding = ref(false)
  const addError = ref<keyof Messages>()
  let pendingInsert: { playlist: Playlist; trackId: string; itemId: string; operationId: string; cached: boolean } | undefined

  function pickPlaylist(track: CatalogTrack | DiscoveryTrack, savedId?: string) {
    pendingTrack.value = track
    savedRecordingId = savedId
    targetPlaylist.value = ''
    addError.value = undefined
  }

  function closePlaylistPicker() {
    pendingTrack.value = undefined
    savedRecordingId = undefined
    targetPlaylist.value = ''
    addError.value = undefined
  }

  async function addToPlaylist() {
    const playlist = options.choices().find((choice) => choice.id === targetPlaylist.value)
    const track = pendingTrack.value
    if (!playlist || !track || adding.value) return
    const savedId = savedRecordingId
    const cached = options.cachedPlaylists()
    if (cached && !options.cachedCatalog()) return
    adding.value = true
    addError.value = undefined
    try {
      let recordingId = track.id
      if ('artist' in track) {
        // This is a metadata-only action. Resolve the current native profile
        // at submission time, even if the visible inventory is out of date.
        const known = await readDiscoveryRecording(track.id)
        if (disposed || pendingTrack.value !== track) return
        const recording = known ?? (savedId
          ? await readPlayerRecording(savedId)
          : cached ? null : await importDiscoveryRecording(track.id))
        if (disposed || pendingTrack.value !== track) return
        if (recording) {
          recordingId = recording.id
          pendingTrack.value = recording
        } else if (savedId) {
          // A ready inventory entry already proves the exact recording ID.
          recordingId = savedId
        } else {
          throw new Error('Recording metadata unavailable')
        }
      }
      if (pendingInsert?.playlist.id !== playlist.id || pendingInsert.trackId !== recordingId) {
        pendingInsert = { playlist, trackId: recordingId, itemId: crypto.randomUUID(), operationId: crypto.randomUUID(), cached }
      }
      const updated = await insertPlaylistTrack(playlist.id, pendingInsert.operationId, {
        action: 'insert', item_id: pendingInsert.itemId, recording_id: recordingId, base_version: pendingInsert.playlist.revision,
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
