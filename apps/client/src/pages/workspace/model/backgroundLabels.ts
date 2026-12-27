import type { BackgroundContext } from '../../../shared/background'
import type { CatalogView, Playlist } from '../../../shared/platform'
import type { PlaybackSessionView } from '../../../widgets/local-player'
import type { WorkspaceSection } from './section'

export function backgroundContext(section: WorkspaceSection, view: CatalogView, playlist: Playlist | undefined, player: PlaybackSessionView | undefined, subtitle: string, playlistBackground: BackgroundContext, albumArtwork: string | null | undefined, downloaded: boolean): BackgroundContext {
  const context: BackgroundContext = {
    trackArtwork: player?.presentation.controller.artwork.value,
    trackDownloaded: downloaded,
    isPlaying: player?.playing,
  }
  if (section === 'catalog') {
    if (playlist) {
      Object.assign(context, playlistBackground)
      context.collectionLabel = { kind: 'playlist', entity_id: playlist.id, title: playlist.title }
    }
    else if (view.kind === 'release' || (view.kind === 'discovery' && view.scope === 'release')) {
      context.collectionArtwork = albumArtwork
      context.collectionLabel = { kind: 'release', entity_id: view.id, title: view.title, artist: view.kind === 'release' ? view.artist : subtitle }
    }
  }
  const id = player?.activeRecordingId
  const snapshot = player?.presentation.controller.snapshot.value
  if (id && snapshot?.title) context.trackLabel = { kind: 'recording', entity_id: id, title: snapshot.title, artist: player?.presentation.controller.artistLabel.value, album: player?.presentation.controller.currentRecording.value?.metadata?.album_title }
  return context
}
