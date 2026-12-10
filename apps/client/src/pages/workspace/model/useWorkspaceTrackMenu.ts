import type { PlaybackTrack, TrackDestination, TrackMenuMode, TrackMenuTarget } from '../../../entities/playback-queue'
import type { CatalogTrack } from '../../../shared/platform'
import { ref } from 'vue'
import { provideTrackMenu } from '../../../entities/playback-queue'

export function useWorkspaceTrackMenu(options: {
  openCatalog: (destination: TrackDestination) => void
  pickPlaylist: (track: CatalogTrack) => void
  enqueue: (track: PlaybackTrack, next: boolean) => void
}) {
  const target = ref<TrackMenuTarget>()
  const mode = ref<TrackMenuMode>('actions')
  const serial = ref(0)
  function close() {
    target.value = undefined
  }
  provideTrackMenu((selected, kind) => {
    mode.value = kind
    target.value = selected
    serial.value++
  })
  function navigate(destination: TrackDestination) {
    close()
    options.openCatalog(destination)
  }
  function queue(track: PlaybackTrack, next: boolean) {
    close()
    options.enqueue(track, next)
  }
  function playlist(track: CatalogTrack) {
    close()
    options.pickPlaylist(track)
  }
  return { target, mode, serial, close, navigate, queue, playlist }
}
