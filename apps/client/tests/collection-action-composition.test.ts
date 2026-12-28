import type { CatalogTrack, DiscoveryTrack, DownloadItem } from '../src/shared/platform'
import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, ref } from 'vue'
import { DiscoveryResults, provideAlbumDownloadQueue } from '../src/features/discover-music'
import { CollectionTrackDownload } from '../src/features/manage-downloads'
import { RecommendationCollectionPage } from '../src/features/recommendations'
import RecommendationDownloadActions from '../src/pages/workspace/ui/RecommendationDownloadActions.vue'
import { createAppI18n } from '../src/shared/i18n'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

const tracks: CatalogTrack[] = [
  { id: 'first', title: 'First song', artists: [], version_kind: 'original' },
  { id: 'second', title: 'Second song', artists: [], version_kind: 'original' },
]

type DownloadState = InstanceType<typeof CollectionTrackDownload>['$props']['state']
interface RowSlot { title: string; state: DownloadState; download: () => void }

it('uses the profile download inventory for Discovery rendering and delegates removal without requeueing', async () => {
  const saved: DownloadItem = { recording_id: 'local', title: 'Discovery song', size_bytes: 100, duration_ms: 5000, identity_keys: ['discovery:123'] }
  const track: DiscoveryTrack = {
    id: '123', title: saved.title, artist: { id: '7', name: 'Artist', artwork: null },
    album: null, duration_ms: 5000, explicit: false,
  }
  const remove = vi.fn()
  vi.mocked(invoke).mockReset().mockResolvedValue(null)
  const app = createApp({
    setup() {
      provideAlbumDownloadQueue(() => 'profile', () => [], () => [saved], () => false)
      return () => h(DiscoveryResults, {
        result: { artists: [], albums: [], tracks: [track], partial: false, next_offset: null },
        search: true, revision: 1, likeState: () => undefined, likeSaving: false, localTracks: [],
        audioBusy: false, sourcePlayback: true, loading: false, downloadItems: [saved], onRemoveDownload: remove,
      }, {
        'track-download': ({ title, state, download }: RowSlot) => h(CollectionTrackDownload, { title, state, onDownload: download }),
      })
    },
  }).use(createAppI18n('en'))
  const host = document.createElement('div')
  app.mount(host)
  try {
    const button = host.querySelector<HTMLButtonElement>('[aria-label="Discovery song downloaded"]')
    expect(button).not.toBeNull()
    button!.click()
    expect(remove).toHaveBeenCalledExactlyOnceWith(saved)
    expect(invoke).not.toHaveBeenCalledWith('download_start', expect.anything())
  } finally {
    app.unmount()
  }
})

describe('recommendation collection action composition', () => {
  it('hands track and batch downloads to the workspace without losing offline availability', async () => {
    const download = vi.fn()
    const profileQueueBusy = ref(true)
    const offline = ref(false)
    const downloaded = new Set(['second'])
    const i18n = createAppI18n('en')
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === 'recommendations') return { items: tracks.map(recording => ({ recording })), has_more: false }
      return null
    })
    let queue!: ReturnType<typeof provideAlbumDownloadQueue>
    const app = createApp({
      setup() {
        queue = provideAlbumDownloadQueue(() => 'profile', () => [], () => [], () => profileQueueBusy.value)
        return () => h(RecommendationCollectionPage, {
          id: 'mix', kind: 'daily_mix', sourcePlayback: true, busy: false, offline: offline.value,
          downloaded, likeState: () => undefined,
        }, {
          'collection-download': (slot: { title: string; tracks: CatalogTrack[]; count: number; offline: boolean }) => h(RecommendationDownloadActions, { ...slot, snapshotId: 'mix' }),
          'track-download': (slot: { track: CatalogTrack; state: DownloadState }) =>
            h(CollectionTrackDownload, { title: slot.track.title, state: slot.state, onDownload: () => download(slot.track.id) }),
        })
      },
    }).use(i18n)
    const host = document.createElement('div')
    document.body.append(host)
    app.mount(host)
    const button = (label: string) => Array.from(host.querySelectorAll('button')).find(el => el.getAttribute('aria-label') === label)
    try {
      await vi.waitFor(() => expect(button('Download First song')).toBeDefined())
      button('Download First song')!.click()
      expect(download).toHaveBeenCalledExactlyOnceWith('first')
      offline.value = true
      await nextTick()
      expect(button('Download First song')?.disabled).toBe(true)
      expect(button('Second song downloaded')?.disabled).toBe(false)
      const batchLabel = i18n.global.t('trackDownload', { title: i18n.global.t('recommendationDailyMix') })
      expect(button(batchLabel)?.disabled).toBe(true)
      offline.value = false
      await nextTick()
      button(batchLabel)!.click()
      // The collection is active while its native request is still in flight.
      await vi.waitFor(() => expect(queue.rows.value.map(row => row.recording_id)).toEqual(['first', 'second']))
      expect(queue.active('snapshot:mix')).toBe(true)
      expect(invoke).not.toHaveBeenCalledWith('download_start', expect.anything())
    } finally {
      app.unmount()
      host.remove()
    }
  })
})
