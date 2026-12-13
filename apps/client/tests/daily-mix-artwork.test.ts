import type { CatalogTrack } from '../src/shared/platform'
import type { RecommendationCollection, RecommendationItem } from '../src/shared/platform/recommendations'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, h, nextTick } from 'vue'
import { createDailyMixArtworkStore, provideDailyMixArtwork } from '../src/features/recommendations/model/dailyMixArtwork'
import { mixArtworkTracks } from '../src/features/recommendations/model/dailyMixSummary'
import DailyMixCollage from '../src/features/recommendations/ui/DailyMixCollage.vue'
import { readCatalogArtwork } from '../src/shared/platform/catalog'
import { readDiscoveryArtwork } from '../src/shared/platform/discovery'
import { readRecommendationItems } from '../src/shared/platform/recommendations'

vi.mock(import('../src/shared/platform/catalog'), async original => ({
  ...await original(),
  readCatalogArtwork: vi.fn(),
}))
vi.mock(import('../src/shared/platform/discovery'), async original => ({
  ...await original(),
  readDiscoveryArtwork: vi.fn(),
}))
vi.mock(import('../src/shared/platform/recommendations'), async original => ({
  ...await original(),
  readRecommendationItems: vi.fn(),
}))

const collection: RecommendationCollection = {
  id: 'mix', kind: 'daily_mix', slot: '2026-12-13', published_at: '2026-12-13T00:00:00Z',
  config_version: 'fixture', state: 'ready',
}
function track(id: string): CatalogTrack {
  return { id, title: id, version_kind: 'unknown', artists: [{ id, name: id }] }
}
const tracks = Array.from({ length: 8 }, (_, index) => track(String(index)))
const expected = mixArtworkTracks(tracks, collection.id).map(item => `data:image/webp;base64,${item.id}`)

describe('shared daily mix collage', () => {
  beforeEach(() => {
    vi.resetAllMocks()
    vi.mocked(readCatalogArtwork).mockImplementation(async (_, id) => `data:image/webp;base64,${id}`)
    vi.mocked(readDiscoveryArtwork).mockResolvedValue(null)
  })

  it('renders the same ordered covers in the home, history and page with only four reads', async () => {
    const element = document.createElement('div')
    const app = createApp({
      setup() {
        provideDailyMixArtwork(() => 'profile')
        return () => h('div', [
          h('div', { id: 'home' }, [h(DailyMixCollage, { id: collection.id, collection, tracks, compact: true })]),
          h('div', { id: 'history' }, [h(DailyMixCollage, { id: collection.id, collection, fetchMissing: true })]),
          h('div', { id: 'page' }, [h(DailyMixCollage, { id: collection.id, collection, tracks: [...tracks].reverse() })]),
        ])
      },
    })
    app.mount(element)
    try {
      await vi.waitFor(() => {
        for (const id of ['home', 'history', 'page']) {
          expect(Array.from(element.querySelectorAll(`#${id} img`), image => image.getAttribute('src'))).toEqual(expected)
        }
      })
      expect(readCatalogArtwork).toHaveBeenCalledTimes(4)
      expect(readRecommendationItems).not.toHaveBeenCalled()
    } finally {
      app.unmount()
    }
  })

  it('deduplicates history requests and reads a complete cached snapshot when home was not opened', async () => {
    const store = createDailyMixArtworkStore()
    const items: RecommendationItem[] = tracks.map((recording, position) => ({
      recording: { ...recording, artists: [], added_at: collection.published_at },
      position, provider_source_ids: [], scoring_source: { kind: 'metadata' },
    }))
    vi.mocked(readRecommendationItems).mockResolvedValueOnce({ collection, items: items.slice(0, 3), has_more: true, next_cursor: 'next', cached: true })
      .mockResolvedValueOnce({ collection, items: items.slice(3), has_more: false, cached: true })
    try {
      await Promise.all([store.ensure(collection), store.ensure(collection)])
      await vi.waitFor(() => expect(store.entries.get(collection.id)?.images.value.filter(Boolean)).toHaveLength(4))
      expect(readRecommendationItems).toHaveBeenCalledTimes(2)
      expect(readRecommendationItems).toHaveBeenNthCalledWith(1, collection.id, false, undefined, true)
      expect(readRecommendationItems).toHaveBeenNthCalledWith(2, collection.id, false, 'next', true)
      expect(readCatalogArtwork).toHaveBeenCalledTimes(4)
    } finally {
      store.clear()
    }
  })

  it('invalidates on republication and rejects old results after profile change', async () => {
    const store = createDailyMixArtworkStore()
    let finish!: (value: string) => void
    vi.mocked(readCatalogArtwork).mockReturnValueOnce(new Promise(resolve => { finish = resolve }))
    try {
      store.publish(collection, tracks)
      const newer = { ...collection, published_at: '2026-12-13T01:00:00Z' }
      store.publish(newer, tracks)
      const entry = store.entries.get(collection.id)
      store.publish(collection, tracks)
      expect(store.entries.get(collection.id)).toBe(entry)
      finish('data:image/webp;base64,obsolete')
      await vi.waitFor(() => expect(entry?.images.value).toEqual(expected))
      store.clear()
      await nextTick()
      expect(store.entries.size).toBe(0)
    } finally {
      store.clear()
    }
  })
})
