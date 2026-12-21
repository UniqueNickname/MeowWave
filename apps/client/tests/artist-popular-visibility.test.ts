import type { CatalogEntry, CatalogTrack, DiscoveryResult, DiscoveryTrack } from '../src/shared/platform'
import { expect, it } from 'vitest'
import { effectScope, ref } from 'vue'
import { useArtistReleaseVisibility } from '../src/features/discover-music'
import { useArtistPopular } from '../src/pages/workspace/model/useArtistPopular'

it('builds both artist queues from visible exact editions before taking the top ten', () => {
  const scope = effectScope()
  try {
    scope.run(() => {
      const visibility = useArtistReleaseVisibility(ref())
      visibility.ready.value = true
      visibility.aliases.value = { '320': 'mc-a-40', 'ne-a-60': 'mc-a-40' }
      const artist = { id: '1', name: 'Fixture', artwork: null }
      const localArtist = { id: artist.id, name: artist.name }
      const hidden = { id: 'mc-a-40', title: 'Shared title', artist, artwork: null }
      const visible = { id: '321', title: 'Shared title', artist, artwork: null }
      const catalog = (id: string, discovery_id?: string): Extract<CatalogEntry, { kind: 'release' }> => ({
        kind: 'release', release: { id, title: 'Shared title', artists: [localArtist], discovery_id },
      })
      const releases = [catalog('local-hidden', hidden.id), catalog('local-visible')]
      const providerTrack = (id: string, album: DiscoveryTrack['album']): DiscoveryTrack => ({
        id, title: id, artist, album, duration_ms: 180000, explicit: false,
      })
      const discoveries: DiscoveryResult = {
        artists: [artist], albums: [hidden, visible], partial: false, next_offset: null,
        tracks: [
          ...Array.from({ length: 10 }, (_, index) => providerTrack(`hidden-${index}`, { ...hidden, id: '320' })),
          providerTrack('no-album', null), providerTrack('another-edition', { ...visible, id: '322' }),
          providerTrack('visible-provider', visible),
        ],
      }
      const localTrack = (id: string, metadata: CatalogTrack['metadata']): Extract<CatalogEntry, { kind: 'recording' }> => ({
        kind: 'recording', recording: { id, title: id, artists: [localArtist], duration_ms: 180000, version_kind: 'original', metadata },
      })
      const local = ref([
        localTrack('hidden-local', { revision: 0, status: 'catalog', release_id: 'local-hidden' }),
        localTrack('visible-local', { revision: 0, status: 'catalog', release_id: 'local-visible' }),
        localTrack('unknown-local', { revision: 0, status: 'incomplete', album_title: 'Shared title' }),
      ])
      const options = useArtistPopular({
        canonical: () => true, settling: () => false, local: () => local.value,
        discovery: () => discoveries, localOnly: () => false, downloaded: () => undefined,
        releases: () => releases, visibility: () => visibility,
      })

      visibility.hidden.value = [{ release_id: 'ne-a-60', title: 'Shared title' }]
      expect(options.artistTracks.value.map(item => item.recording.id)).toEqual(['visible-local'])
      expect(options.artistQueue.value.map(x => x.kind === 'catalog' ? x.recording.id : '')).toEqual(['visible-local'])
      local.value = local.value.filter(item => item.recording.id !== 'visible-local')
      expect(options.showGroupPopular.value).toBe(true)
      expect(options.artistQueue.value.map(x => x.kind === 'discovery' ? x.track.id : '')).toEqual(['visible-provider'])
      visibility.hidden.value = []
      expect(options.popularDiscovery.value).toHaveLength(10)
      expect(options.artistQueue.value[0]).toMatchObject({ kind: 'catalog', recording: { id: 'hidden-local' } })
    })
  } finally {
    scope.stop()
  }
})
