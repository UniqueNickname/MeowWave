import type { RecommendationCollection, RecommendationItem, RecommendationStation } from '../../../shared/platform/recommendations'
import type { ThematicCollection } from './thematicCollections'
import { ref, watch } from 'vue'
import { readRecommendationCollections, readRecommendationItems, readRecommendationStations } from '../../../shared/platform/recommendations'
import { readCollectionSnapshot } from './collectionSnapshot'
import { acousticMixNumber, latestThematicCollections } from './thematicCollections'
import { hasMoreWeeklyReleases, weeklyReleaseCards } from './weeklyReleaseCards'

export const weeklyHomeLimit = 10

export function useRecommendationHome(
  scope: () => string | undefined,
  canRefresh: () => boolean,
) {
  const daily = ref<RecommendationCollection>()
  const weekly = ref<RecommendationCollection>()
  const mix = ref<RecommendationItem[]>([])
  const releases = ref<RecommendationItem[]>([])
  const weeklyHasMore = ref(false)
  const stationsHaveNextPage = ref(false)
  const stations = ref<RecommendationStation[]>([])
  const acoustic = ref<ThematicCollection[]>([])
  const discovery = ref<ThematicCollection[]>([])
  const forgotten = ref<ThematicCollection[]>([])
  const thematic = ref<ThematicCollection[]>([])
  const stationsCached = ref(false)
  const mixCached = ref(false)
  const loading = ref(false)

  watch(scope, (identity, _, onCleanup) => {
    let active = true
    let refresh: ReturnType<typeof setInterval> | undefined
    let stopActivation: (() => void) | undefined
    onCleanup(() => {
      active = false
      clearInterval(refresh)
      stopActivation?.()
    })
    daily.value = undefined
    weekly.value = undefined
    mix.value = []
    releases.value = []
    weeklyHasMore.value = false
    stationsHaveNextPage.value = false
    stations.value = []
    thematic.value = []
    acoustic.value = []
    discovery.value = []
    forgotten.value = []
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
        if (daily.value && new Date(daily.value.published_at).getTime() > new Date(published.published_at).getTime()) return
        daily.value = published
        mix.value = snapshot.items
        mixCached.value = snapshot.cached
      } else {
        const page = await readRecommendationItems(current.id, true, undefined, cacheOnly)
        if (!active) return
        const previewCount = Math.min(weeklyHomeLimit, weeklyReleaseCards(page.items).length)
        if (weekly.value?.id !== current.id || Math.min(weeklyHomeLimit, weeklyReleaseCards(releases.value).length) !== previewCount) {
          weeklyHasMore.value = false
        }
        weekly.value = current
        releases.value = page.items
        if (!previewCount) return

        const more = await hasMoreWeeklyReleases(previewCount,
          cursor => readRecommendationItems(current.id, false, cursor, cacheOnly), () => active)
          .catch(() => undefined)
        if (active && more !== undefined) weeklyHasMore.value = more
      }
    }

    async function shelves(kind: 'thematic' | 'acoustic' | 'discovery' | 'forgotten', cacheOnly = false) {
      const target = { thematic, acoustic, discovery, forgotten }[kind]
      const listing = await readRecommendationCollections(kind, cacheOnly)
      if (!active) return
      const current = kind === 'thematic' ? latestThematicCollections(listing.items) : kind !== 'acoustic'
        ? listing.items.filter(item => item.kind === kind && item.state !== 'stale').slice(0, 1) : listing.items
        .filter(item => item.kind === kind && item.series_id && item.state !== 'stale')
        .sort((a, b) => (acousticMixNumber(a) ?? Infinity) - (acousticMixNumber(b) ?? Infinity))
        .slice(0, 5)
      const previous = new Map(target.value.map(item => [item.collection.id, item]))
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
      if (available.length || !current.length) target.value = available
    }

    async function radio(cacheOnly = false) {
      const { items, cached, next_cursor: cursor } = await readRecommendationStations(undefined, cacheOnly)
      if (!active) return
      stations.value = items
      stationsCached.value = cached === true
      stationsHaveNextPage.value = Boolean(cursor && !cached && !cacheOnly)
    }
    const prime = async (load: (cacheOnly?: boolean) => Promise<void>) => {
      await load(true).catch(() => undefined)
      if (active) await load()
    }
    void Promise.allSettled([
      prime(cache => collection('daily_mix', cache)),
      prime(cache => collection('weekly_releases', cache)),
      prime(radio),
      prime(cache => shelves('thematic', cache)),
      prime(cache => shelves('acoustic', cache)),
      prime(cache => shelves('discovery', cache)),
      prime(cache => shelves('forgotten', cache)),
    ]).then(() => {
      if (active) loading.value = false
    })
    stopActivation = watch(canRefresh, (foreground) => {
      if (foreground && active && !loading.value) void collection('daily_mix').catch(() => undefined)
    })
    let refreshing = false
    refresh = setInterval(async () => {
      if (!active || loading.value || refreshing || !canRefresh()) return
      refreshing = true
      try {
        await Promise.allSettled([collection('daily_mix'), collection('weekly_releases'), radio(), shelves('thematic'), shelves('acoustic'), shelves('discovery'), shelves('forgotten')])
      } catch {
        // Keep the last published mix available during a temporary request failure.
      } finally {
        refreshing = false
      }
    }, 30_000)
  }, { immediate: true })

  return { daily, weekly, mix, releases, stations, thematic, acoustic, discovery, forgotten, stationsCached, mixCached, weeklyHasMore, stationsHaveNextPage, loading }
}
