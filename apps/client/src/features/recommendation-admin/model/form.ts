import type { RecommendationGenerationPolicy, RecommendationRule, RecommendationSettings, RecommendationSettingsChange } from '../../../shared/platform'

export const limits = {
  daily_size: [1, 50],
  daily_familiar_pct: [0, 100],
  thematic_size: [1, 40],
  thematic_count: [1, 6],
  thematic_familiar_pct: [0, 100],
  weekly_home_size: [1, 30],
  acoustic_size: [3, 40],
  acoustic_count: [1, 5],
  acoustic_familiar_pct: [0, 100],
  discovery_size: [3, 40],
  forgotten_size: [3, 40],
  radio_size: [1, 50],
  radio_familiar_pct: [0, 100],
} as const satisfies Record<keyof RecommendationGenerationPolicy, readonly [number, number]>

const integerInput = /^\d{1,5}$/
const localTime = /^(?:[01]\d|2[0-3]):[0-5]\d$/

export const generationKeys = Object.keys(limits) as (keyof RecommendationGenerationPolicy)[]
export const ruleGenerationKeys: Partial<Record<RecommendationRule['kind'], (keyof RecommendationGenerationPolicy)[]>> = {
  daily_mix: ['daily_size', 'daily_familiar_pct'],
  weekly_releases: ['weekly_home_size'],
  thematic: ['thematic_size', 'thematic_count', 'thematic_familiar_pct'],
  acoustic: ['acoustic_size', 'acoustic_count', 'acoustic_familiar_pct'],
  discovery: ['discovery_size'],
  forgotten: ['forgotten_size'],
}
export const radioGenerationKeys = ['radio_size', 'radio_familiar_pct'] as const

export interface RuleDraft extends Omit<RecommendationRule, 'interval_days' | 'local_time' | 'timezone'> {
  interval_days: string
  local_time: string
  timezone: string
}

export interface Draft {
  rules: RuleDraft[]
  timezone: string | null
  custom: boolean
  generation: Record<keyof RecommendationGenerationPolicy, string>
  workers: string
  pause: string
  recording: string
  artist: string
}

export function toDraft(settings: RecommendationSettings): Draft {
  const { config } = settings
  const zones = new Set(config.rules.map(rule => rule.timezone ?? ''))
  return {
    timezone: zones.size > 1 ? null : (config.rules[0]?.timezone ?? ''),
    rules: config.rules.map(rule => ({
      ...rule, interval_days: String(rule.interval_days), local_time: rule.local_time ?? '', timezone: rule.timezone ?? '',
    })),
    custom: config.generation != null,
    generation: Object.fromEntries(generationKeys.map(key => [key, String(settings.effective_generation[key])])) as Draft['generation'],
    workers: String(config.dispatch.max_concurrent),
    pause: String(config.dispatch.pause_ms),
    recording: String(config.freshness.recording),
    artist: String(config.freshness.artist),
  }
}

function valid(value: string, [min, max]: readonly [number, number]) {
  return integerInput.test(value) && Number(value) >= min && Number(value) <= max
}

function validRule(rule: RuleDraft) {
  const time = rule.local_time.trim()
  return valid(rule.interval_days, [1, 90])
    && (localTime.test(time) || (!time && ['daily_mix', 'weekly_releases'].includes(rule.kind)))
}

export function changeFromDraft(draft: Draft, version: number): RecommendationSettingsChange | undefined {
  if (!draft.rules.every(validRule) || (draft.timezone?.trim().length ?? 0) > 64
    || !valid(draft.workers, [1, 2]) || !valid(draft.pause, [0, 30000])
    || !valid(draft.recording, [1, 30]) || !valid(draft.artist, [1, 30])
    || (draft.custom && !generationKeys.every(key => valid(draft.generation[key], limits[key]))))
    return undefined

  return {
    action: 'save',
    version,
    config: {
      rules: draft.rules.map(rule => ({
        ...rule, interval_days: Number(rule.interval_days),
        timezone: (draft.timezone ?? rule.timezone).trim() || null,
        local_time: rule.local_time.trim() || null,
      })),
      dispatch: { max_concurrent: Number(draft.workers), pause_ms: Number(draft.pause) },
      freshness: { recording: Number(draft.recording), artist: Number(draft.artist) },
      generation: draft.custom
        ? Object.fromEntries(generationKeys.map(key => [key, Number(draft.generation[key])])) as RecommendationGenerationPolicy
        : null,
    },
  }
}
