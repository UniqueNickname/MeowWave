import type { RecommendationCollection, RecommendationItem, RecommendationStation } from '../../../shared/platform/recommendations'
import type { ThematicCollection } from './thematicCollections'
import { ref, watch } from 'vue'
import { readRecommendationCollections, readRecommendationItems, readRecommendationStations } from '../../../shared/platform/recommendations'
import { readCollectionSnapshot } from './collectionSnapshot'
import { latestThematicCollections } from './thematicCollections'

export function useRecommendationHome(
  scope: () => string | undefined,
  canRefresh: () => boolean,
) {
  const daily = ref<RecommendationCollection>()
  const weekly = ref<RecommendationCollection>()
  const mix = ref<RecommendationItem[]>([])
  const releases = ref<RecommendationItem[]>([])
  const stations = ref<RecommendationStation[]>([])
  const thematic = ref<ThematicCollection[]>([])
  const stationsCached = ref(false)
  const mixCached = ref(false)
  const loading = ref(false)

  watch(scope, (identity, _, onCleanup) => {
    let active = true
    let refresh: ReturnType<typeof setInterval> | undefined
    onCleanup(() => {
      active = false
      clearInterval(refresh)
    })
    daily.value = undefined
    weekly.value = undefined
    mix.value = []
    releases.value = []
    stations.value = []
    thematic.value = []
    stationsCached.value = false
    mixCached.value = false
    loading.value = Boolean(identity)
    if (!identity) return

    async function collection(kind: 'daily_mix' | 'weekly_releases', cacheOnly = false) {
      const { items } = await readRecommendationCollections(kind, cacheOnly)
      const current = items.find(item => item.state === 'ready' || item.state === 'partial')
      if (!active) return
      if (!current) {
        if (kind === 'weekly_releases' && !weekly.value) weekly.value = items[0]
        return
      }
      if (kind === 'daily_mix') {
        const snapshot = await readCollectionSnapshot(current.id, () => active,
          (id, home, cursor) => readRecommendationItems(id, home, cursor, cacheOnly))
        if (!active || !snapshot) return
        const published = snapshot.collection ?? current
        if (daily.value?.id === published.id && daily.value.published_at > published.published_at) return
        daily.value = published
        mix.value = snapshot.items
        mixCached.value = snapshot.cached
      } else {
        const page = await readRecommendationItems(current.id, true, undefined, cacheOnly)
        if (!active) return
        weekly.value = current
        releases.value = page.items
      }
    }

    async function themes(cacheOnly = false) {
      const listing = await readRecommendationCollections('thematic', cacheOnly)
      if (!active) return
      const current = latestThematicCollections(listing.items)
      const previous = new Map(thematic.value.map(item => [item.collection.id, item]))
      const pages = await Promise.allSettled(current.map(async (collection): Promise<ThematicCollection> => {
        const existing = previous.get(collection.id)
        if (existing && !existing.cached) return existing
        const page = await readRecommendationItems(collection.id, false, undefined, cacheOnly)
        return { collection, items: page.items, cached: Boolean(listing.cached || page.cached) }
      }))
      if (!active) return
      const available = pages.flatMap((page, index) => {
        if (page.status === 'fulfilled') return [page.value]
        const old = previous.get(current[index]!.id)
        return old ? [old] : []
      })
      if (available.length || !current.length) thematic.value = available
    }

    async function radio(cacheOnly = false) {
      const { items, cached } = await readRecommendationStations(undefined, cacheOnly)
      if (!active) return
      stations.value = items
      stationsCached.value = cached === true
    }
    const prime = async (load: (cacheOnly?: boolean) => Promise<void>) => {
      await load(true).catch(() => undefined)
      if (active) await load()
    }
    void Promise.allSettled([
      prime(cache => collection('daily_mix', cache)),
      prime(cache => collection('weekly_releases', cache)),
      prime(radio),
      prime(themes),
    ]).then(() => {
      if (active) loading.value = false
    })
    let refreshing = false
    refresh = setInterval(async () => {
      if (!active || loading.value || refreshing || !canRefresh()) return
      refreshing = true
      try {
        await Promise.allSettled([collection('daily_mix'), collection('weekly_releases'), radio(), themes()])
      } catch {
        // Keep the last published mix available during a temporary request failure.
      } finally {
        refreshing = false
      }
    }, 30_000)
  }, { immediate: true })

  return { daily, weekly, mix, releases, stations, thematic, stationsCached, mixCached, loading }
}
