import type { Messages } from '../../../shared/i18n'
import type { RecommendationCollection, RecommendationItem } from '../../../shared/platform/recommendations'
import { mixArtists } from './dailyMixSummary'
import { acousticMixNumber, knownThematicTitleKey } from './thematicCollections'

type Translate = (key: keyof Messages, named?: Record<string, string | number>) => string

function validNames(names: readonly unknown[]): string[] {
  const seen = new Set<string>()
  return names.flatMap((name) => {
    if (typeof name !== 'string') return []
    const text = name.trim()
    const key = text.toLowerCase()
    if (!text || text.length > 240 || seen.has(key)) return []
    seen.add(key)
    return [text]
  })
}

export function acousticPresentation(
  t: Translate,
  collection?: RecommendationCollection | null,
  items: readonly RecommendationItem[] = [],
) {
  const vars = collection?.title_vars
  const stored = Array.isArray(vars?.preview_artists) ? validNames(vars.preview_artists.slice(0, 3)) : []
  const names = stored.length ? stored : validNames(mixArtists(items.flatMap(item => item.recording ? [item.recording] : [])))
  const preview = names.slice(0, 3).join(', ')
  const more = stored.length ? vars?.more_artists === true : names.length > 3
  const artistPreview = more && preview ? t('recommendationMixArtists', { artists: preview }) : preview
  const theme = knownThematicTitleKey(vars?.title_key)
  const number = acousticMixNumber(collection ?? undefined)
  const title = theme
    ? t('recommendationAcousticTheme', { theme: t(theme) })
    : names[0] ? t('recommendationAcousticArtist', { artist: names[0] })
      : number ? t('recommendationAcousticMix', { number }) : t('recommendationAcousticSingle')
  return { title, artistPreview }
}
