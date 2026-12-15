import type { PlaybackTrack, TrackDestination, TrackMenuMode, TrackMenuTarget } from '../../../entities/playback-queue'
import type { CatalogTrack, DiscoveryTrack } from '../../../shared/platform'
import { ref } from 'vue'
import { provideTrackMenu } from '../../../entities/playback-queue'

export function useWorkspaceTrackMenu(options: {
  openCatalog: (destination: TrackDestination) => void
  pickPlaylist: (track: CatalogTrack | DiscoveryTrack, savedId?: string) => void
  enqueue: (track: PlaybackTrack, next: boolean) => void
}) {
  const target = ref<TrackMenuTarget>()
  const mode = ref<TrackMenuMode>('actions')
  const serial = ref(0)
  function close() {
    target.value = undefined
  }
  provideTrackMenu((selected, kind) => {
    if (kind === 'artists') {
      const artists = selected.artists ?? (selected.track?.kind === 'catalog'
        ? selected.track.recording.artists.map(artist => ({ kind: 'artist' as const, id: artist.id, title: artist.name }))
        : undefined)
      if (artists?.length === 1) {
        options.openCatalog(artists[0]!)
        return
      }
    }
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
  function playlist(track: CatalogTrack | DiscoveryTrack, savedId?: string) {
    close()
    options.pickPlaylist(track, savedId)
  }
  return { target, mode, serial, close, navigate, queue, playlist }
}
