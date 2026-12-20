import type { RecommendationItem, RecommendationPage } from '../../../shared/platform/recommendations'

export function weeklyReleaseCards(items: readonly RecommendationItem[]) {
  const releases = new Map<string, NonNullable<RecommendationItem['release']>>()
  for (const { release } of items) {
    if (release && !releases.has(release.id)) releases.set(release.id, release)
  }
  return [...releases.values()]
}

export async function hasMoreWeeklyReleases(
  previewCount: number,
  read: (cursor?: string) => Promise<RecommendationPage<RecommendationItem>>,
  current: () => boolean,
) {
  const ids = new Set<string>()
  const cursors = new Set<string>()
  let cursor: string | undefined
  do {
    const page = await read(cursor)
    if (!current()) return false
    for (const release of weeklyReleaseCards(page.items)) ids.add(release.id)
    if (ids.size > previewCount) return true
    cursor = page.next_cursor
    if (!cursor || page.cached || cursors.has(cursor)) return false
    cursors.add(cursor)
  } while (true)
}
