import type { Messages } from '../../../shared/i18n'
import type { RecommendationCollection, RecommendationItem } from '../../../shared/platform/recommendations'

export interface ThematicCollection {
  collection: RecommendationCollection
  items: RecommendationItem[]
  cached: boolean
}

const titleKeys: Readonly<Record<string, keyof Messages>> = {
  'thematic.decade_2010s': 'thematicDecade2010s',
  'thematic.decade_2020s': 'thematicDecade2020s',
  'thematic.rock': 'thematicRock',
  'thematic.metal': 'thematicMetal',
  'thematic.electronic': 'thematicElectronic',
  'thematic.hip_hop': 'thematicHipHop',
  'thematic.game_music': 'thematicGameMusic',
  'thematic.anime': 'thematicAnime',
  'thematic.japanese_rock': 'thematicJapaneseRock',
  'thematic.alternative_metal': 'thematicAlternativeMetal',
  'thematic.industrial_metal': 'thematicIndustrialMetal',
  'thematic.heavy': 'thematicHeavy',
  'thematic.rock_2000s': 'thematicRock2000s',
  'thematic.rock_2010s': 'thematicRock2010s',
  'thematic.synthwave': 'thematicSynthwave',
  'thematic.darkwave': 'thematicDarkwave',
  'thematic.night_drive': 'thematicNightDrive',
  'thematic.workout': 'thematicWorkout',
  'thematic.energetic': 'thematicEnergetic',
  'thematic.calm': 'thematicCalm',
  'thematic.atmospheric': 'thematicAtmospheric',
  'thematic.instrumental': 'thematicInstrumental',
  'thematic.female_vocal': 'thematicFemaleVocal',
}

export function knownThematicTitleKey(title: unknown): keyof Messages | undefined {
  return typeof title === 'string' && Object.hasOwn(titleKeys, title) ? titleKeys[title] : undefined
}

export function thematicTitleKey(collection: RecommendationCollection): keyof Messages {
  return knownThematicTitleKey(collection.title_vars?.title_key) ?? 'recommendationThematic'
}

export function acousticMixNumber(collection?: RecommendationCollection): number | undefined {
  const number = collection?.title_vars?.mix_number
  return typeof number === 'number' && Number.isSafeInteger(number) && number > 0 ? number : undefined
}

export function latestThematicCollections(items: readonly RecommendationCollection[]): RecommendationCollection[] {
  const valid = items.filter(item => item.kind === 'thematic' && (item.state === 'ready' || item.state === 'partial'))
  const slot = valid[0]?.slot
  const seen = new Set<string>()
  return valid.filter((item) => {
    const key = item.template_id ?? item.id
    if (item.slot !== slot || seen.has(key)) return false
    seen.add(key)
    return true
  }).slice(0, 6)
}

export function specializedTitleKey(kind: RecommendationCollection['kind']): keyof Messages | undefined {
  if (kind === 'discovery') return 'recommendationDiscovery'
  if (kind === 'forgotten') return 'recommendationForgotten'
}


export function collectionArtworkKey(collection: RecommendationCollection): string {
  return collection.series_id ?? collection.template_id
    ?? (specializedTitleKey(collection.kind) ? `specialized/${collection.kind}` : collection.id)
}
