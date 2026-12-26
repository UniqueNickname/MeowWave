import type { components } from '@meowwave/api-client'
import { invoke } from './invoke'

export type AndroidMediaWorkKind = 'lyrics' | 'embeddings' | 'artwork'
export type AndroidMediaWork = components['schemas']['PersonalMediaWork']
export type AndroidMediaWorkRow = components['schemas']['PersonalMediaWorkItem']
export type AndroidArtworkWork = components['schemas']['BackgroundArtworkQueue']
export const androidMediaWork = {
  tracks: (kind: Exclude<AndroidMediaWorkKind, 'artwork'>) => invoke<AndroidMediaWork>('android_personal', { request: { action: 'media_work', kind } }),
  artwork: () => invoke<AndroidArtworkWork>('android_personal', { request: { action: 'media_work', kind: 'artwork' } }),
}
