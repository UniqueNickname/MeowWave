import type { components } from '@meowwave/api-client'
import { isTauri } from '@tauri-apps/api/core'
import { invoke } from './invoke'

export const backgroundFileLimit = 12 * 1024 * 1024

export function readAmbientBackground(): Promise<string | null> {
  return isTauri() ? invoke('ambient_background_read') : Promise.resolve(null)
}

export function clearAmbientBackground(): Promise<void> {
  return isTauri() ? invoke('ambient_background_clear') : Promise.resolve()
}

export async function saveAmbientBackground(file: File): Promise<string> {
  if (!file.size || file.size > backgroundFileLimit)
    throw new Error('BACKGROUND_INVALID_IMAGE')
  const encoded = await new Promise<string>((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => {
      if (typeof reader.result !== 'string') reject(new Error('BACKGROUND_INVALID_IMAGE'))
      else resolve(reader.result.slice(reader.result.indexOf(',') + 1))
    }
    reader.onerror = () => reject(new Error('BACKGROUND_INVALID_IMAGE'))
    reader.readAsDataURL(file)
  })
  return invoke('ambient_background_save', { image: encoded })
}

/** The enhanced version is a separate, shared backdrop; original artwork is never replaced. */
export function readBackgroundVariant(artwork: string, pin: boolean): Promise<string | null> {
  return isTauri() ? invoke('ambient_background_variant', { artwork, pin }) : Promise.resolve(null)
}


export interface BackgroundArtworkQueue {
  server: components['schemas']['BackgroundArtworkQueue'] | null
  local_total: number
  local_items: { recording_id: string; title: string }[]
}

export function readBackgroundArtworkQueue(): Promise<BackgroundArtworkQueue> {
  return invoke('ambient_background_queue')
}
