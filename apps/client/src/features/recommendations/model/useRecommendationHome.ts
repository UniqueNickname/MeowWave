import type { RecommendationCollection, RecommendationItem, RecommendationStation } from '../../../shared/platform/recommendations'
import { ref, watch } from 'vue'
import { readRecommendationCollections, readRecommendationItems, readRecommendationStations } from '../../../shared/platform/recommendations'

export function useRecommendationHome(scope: () => string | undefined) {
  const daily = ref<RecommendationCollection>()
  const weekly = ref<RecommendationCollection>()
  const mix = ref<RecommendationItem[]>([])
  const releases = ref<RecommendationItem[]>([])
  const stations = ref<RecommendationStation[]>([])
  const mixCached = ref(false)
  const loading = ref(false)

  watch(scope, (identity, _, onCleanup) => {
    let active = true
    onCleanup(() => { active = false })
    daily.value = undefined
    weekly.value = undefined
    mix.value = []
    releases.value = []
    stations.value = []
    mixCached.value = false
    loading.value = Boolean(identity)
    if (!identity) return

    async function collection(kind: 'daily_mix' | 'weekly_releases') {
      const { items, cached } = await readRecommendationCollections(kind)
      const current = items.find(item => item.state === 'ready' || item.state === 'partial')
      if (!current) return
      const page = await readRecommendationItems(current.id, kind === 'weekly_releases')
      if (!active) return
      if (kind === 'daily_mix') {
        daily.value = current
        mix.value = page.items
        mixCached.value = Boolean(cached || page.cached)
      } else {
        weekly.value = current
        releases.value = page.items
      }
    }

    const radio = readRecommendationStations().then(({ items }) => {
      if (active) stations.value = items
    })
    void Promise.allSettled([collection('daily_mix'), collection('weekly_releases'), radio]).then(() => {
      if (active) loading.value = false
    })
  }, { immediate: true })

  return { daily, weekly, mix, releases, stations, mixCached, loading }
}
