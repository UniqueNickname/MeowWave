import type { RecommendationCollection, RecommendationItem, RecommendationStation } from '../../../shared/platform/recommendations'
import { ref, watch } from 'vue'
import { readRecommendationCollections, readRecommendationItems, readRecommendationStations } from '../../../shared/platform/recommendations'

export function useRecommendationHome(
  scope: () => string | undefined,
  canRefresh: () => boolean,
) {
  const daily = ref<RecommendationCollection>()
  const weekly = ref<RecommendationCollection>()
  const mix = ref<RecommendationItem[]>([])
  const releases = ref<RecommendationItem[]>([])
  const stations = ref<RecommendationStation[]>([])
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
    stationsCached.value = false
    mixCached.value = false
    loading.value = Boolean(identity)
    if (!identity) return

    async function collection(kind: 'daily_mix' | 'weekly_releases') {
      const { items } = await readRecommendationCollections(kind)
      const current = items.find(item => item.state === 'ready' || item.state === 'partial')
      if (!current || !active) return
      if (kind === 'daily_mix' && daily.value?.id === current.id
        && daily.value.published_at === current.published_at && !mixCached.value) return
      const page = await readRecommendationItems(current.id, kind === 'weekly_releases')
      if (!active) return
      if (kind === 'daily_mix') {
        daily.value = current
        mix.value = page.items
        mixCached.value = page.cached === true
      } else {
        weekly.value = current
        releases.value = page.items
      }
    }

    async function radio() {
      const { items, cached } = await readRecommendationStations()
      if (!active) return
      stations.value = items
      stationsCached.value = cached === true
    }
    void Promise.allSettled([collection('daily_mix'), collection('weekly_releases'), radio()]).then(() => {
      if (active) loading.value = false
    })
    let refreshing = false
    refresh = setInterval(async () => {
      if (!active || loading.value || refreshing || !canRefresh()) return
      refreshing = true
      try {
        await Promise.allSettled([collection('daily_mix'), collection('weekly_releases'), radio()])
      } catch {
        // Keep the last published mix available during a temporary request failure.
      } finally {
        refreshing = false
      }
    }, 30_000)
  }, { immediate: true })

  return { daily, weekly, mix, releases, stations, stationsCached, mixCached, loading }
}
