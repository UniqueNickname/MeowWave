import type { RouteLocationNormalizedLoaded, Router } from 'vue-router'
import { watch } from 'vue'
import { readRecommendationCollections } from '../../../shared/platform/recommendations'

export function useCurrentRecommendationRoute(route: RouteLocationNormalizedLoaded, router: Router, status: () => string) {
  watch([() => route.name, status], async ([name, status]) => {
    if (status !== 'active' || (name !== 'daily-current' && name !== 'weekly-current')) return
    const path = route.fullPath
    const kind = name === 'daily-current' ? 'daily_mix' : 'weekly_releases'
    try {
      const page = await readRecommendationCollections(kind)
      if (path !== route.fullPath) return
      const collection = page.items.find(item => item.state === 'ready' || item.state === 'partial')
      if (collection) await router.replace({ name: 'recommendation', params: { kind, id: collection.id } })
    } catch { /* The existing Home content remains available. */ }
  }, { immediate: true })
}
