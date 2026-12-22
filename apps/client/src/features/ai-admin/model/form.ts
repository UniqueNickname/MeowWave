import type { AiSettings, AiSettingsChange, AiSettingsConfig } from '../../../shared/platform'

export interface Draft {
  enabled: boolean
  base_url: string
  api_key: string
  model: string
}

export function emptyDraft(): Draft {
  return { enabled: false, base_url: '', api_key: '', model: '' }
}

export function toDraft(settings: AiSettings): Draft {
  const { config } = settings
  return {
    enabled: config.enabled,
    base_url: config.base_url ?? '',
    api_key: config.api_key ?? '',
    model: config.model ?? '',
  }
}

const HTTP_ADDRESS = /^https?:\/\/\S+$/

function configFrom(draft: Draft): AiSettingsConfig | undefined {
  const base = draft.base_url.trim()
  const key = draft.api_key.trim()
  const model = draft.model.trim()
  if (draft.enabled && !model) return undefined
  if (base.length > 2048 || key.length > 512 || model.length > 128) return undefined
  if (base && !HTTP_ADDRESS.test(base)) return undefined
  return { enabled: draft.enabled, base_url: base || null, api_key: key || null, model: model || null }
}

export function changeFromDraft(draft: Draft, version: number): AiSettingsChange | undefined {
  const config = configFrom(draft)
  return config && { action: 'save', version, config }
}

export function checkConfig(draft: Draft): AiSettingsConfig | undefined {
  return configFrom(draft)
}