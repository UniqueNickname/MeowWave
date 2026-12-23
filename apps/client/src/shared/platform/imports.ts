import type { components } from '@meowwave/api-client'
import { invoke } from './invoke'

export type ImportItemInput = components['schemas']['ImportItemInput']
export type ImportSource = components['schemas']['ImportPreviewInput']['source']
export interface ImportPreviewResult {
  preview: components['schemas']['ImportPreview']
  previously_applied?: components['schemas']['ImportPreviouslyApplied'] | null
}
export type ImportConfirmResult = components['schemas']['ImportConfirmResult'] & { like_failed?: string[] }

export interface ImportConfirmation {
  preview_id: string
  operation_id: string
  playlist_id: string
  title: string
  resolutions: { line_id: string; recording_id: string }[]
  skip: string[]
  also_like: boolean
  retry_yandex?: boolean
}

export function previewImport(source: ImportSource, items: ImportItemInput[]): Promise<ImportPreviewResult> {
  return invoke('import_preview', { input: { source, items } })
}

export function confirmImport(input: ImportConfirmation): Promise<ImportConfirmResult> {
  return invoke('import_confirm', { input })
}

export type YandexAnalysisInput = components['schemas']['YandexImportAnalysisInput']
export type YandexAnalysisResult = components['schemas']['YandexImportAnalysisResult']

export function analyzeYandexImport(input: YandexAnalysisInput): Promise<YandexAnalysisResult> {
  return invoke('import_yandex_analyze', { input })
}

export interface YandexStatus {
  login: string | null
  device_login: boolean
  remember_supported: boolean
  open_browser_supported: boolean
}

export interface YandexCollection {
  id: string
  title: string
  count: number | null
}

export interface YandexTrack {
  provider_ref: string
  title: string
  artists: string[]
  duration_ms: number | null
  album?: string | null
  available: boolean
}

export interface YandexSnapshot {
  title: string
  tracks: YandexTrack[]
  omitted: number
}

export interface YandexCode {
  user_code: string
  expires_in: number
  interval: number
}

export function yandexStatus(): Promise<YandexStatus> {
  return invoke('yandex_music', { action: { kind: 'status' } })
}

export function connectYandex(token: string, remember = false): Promise<{ login: string }> {
  return invoke('yandex_music', { action: { kind: 'connect', token, remember } })
}

export function startYandexLogin(remember = false): Promise<YandexCode> {
  return invoke('yandex_music', { action: { kind: 'start', remember } })
}

export function pollYandexLogin(): Promise<{ login?: string; pending?: boolean; retry_after?: number }> {
  return invoke('yandex_music', { action: { kind: 'poll' } })
}

export function cancelYandexLogin(): Promise<void> {
  return invoke('yandex_music', { action: { kind: 'cancel_login' } })
}

export function openYandexDevicePage(): Promise<void> {
  return invoke('yandex_music', { action: { kind: 'open_device_page' } })
}

export function disconnectYandex(): Promise<void> {
  return invoke('yandex_music', { action: { kind: 'disconnect' } })
}

export function readYandexCollections(): Promise<{ collections: YandexCollection[] }> {
  return invoke('yandex_music', { action: { kind: 'collections' } })
}

export function readYandexTracks(collectionId: string): Promise<YandexSnapshot> {
  return invoke('yandex_music', { action: { kind: 'tracks', collection_id: collectionId } })
}

export function readYandexPlaylist(url: string): Promise<YandexSnapshot> {
  return invoke('yandex_music', { action: { kind: 'public_playlist', url } })
}

export interface YandexSavedItem {
  id: string
  title: string
  artist: string | null
}

export function readYandexSaved(kind: 'albums' | 'artists'): Promise<{ items: YandexSavedItem[]; omitted: number }> {
  return invoke('yandex_music', { action: { kind: 'saved', collection_kind: kind } })
}

export function readImportJobs(): Promise<{ scope: string; jobs: unknown[]; log_directory?: string; log_failed?: boolean }> {
  return invoke('import_jobs')
}

export function saveImportJobs(scope: string, jobs: unknown[]): Promise<{ log_directory?: string; log_failed?: boolean }> {
  return invoke('import_jobs', { scope, jobs })
}
