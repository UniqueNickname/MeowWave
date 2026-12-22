import type { components } from '@meowwave/api-client'
import { invoke } from './invoke'

export type AiSettings = components['schemas']['AiSettings']
export type AiSettingsChange = components['schemas']['AiSettingsChange']
export type AiSettingsConfig = components['schemas']['AiSettingsConfig']
export type AiConnectionCheck = components['schemas']['AiConnectionCheck']

export function readAiSettings(): Promise<AiSettings> {
  return invoke('ai_admin_read')
}

export function saveAiSettings(change: AiSettingsChange, requestId: string): Promise<{ version: number }> {
  return invoke('ai_admin_save', { change, requestId })
}

export function checkAiConnection(config: AiSettingsConfig): Promise<AiConnectionCheck> {
  return invoke('ai_admin_check', { config })
}