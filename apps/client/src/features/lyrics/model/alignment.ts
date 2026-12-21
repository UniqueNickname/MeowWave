import type { Ref } from 'vue'
import type { LyricsQuery, LyricsVariant } from './types'
import { isTauri } from '@tauri-apps/api/core'
import { computed, getCurrentScope, onScopeDispose, ref, shallowRef, watch } from 'vue'
import { invoke } from '../../../shared/platform'

export type AlignmentAction = 'enqueue' | 'pause' | 'resume' | 'cancel' | 'retry'
export type AlignmentState = 'queued' | 'running' | 'paused' | 'cancelled' | 'failed' | 'completed'
export interface AlignmentStatus {
  available: boolean
  configured: boolean
  state?: AlignmentState | null
  error?: string | null
  coverage?: number | null
  confidence?: number | null
  candidate?: LyricsVariant | null
}

async function alignmentRequest(action: AlignmentAction | 'status', query: LyricsQuery) {
  const { recording_id, preference_id: _, ...metadata } = query
  return invoke<AlignmentStatus | null>('lyrics_alignment', { request: { action, recording_id, query: metadata } })
}

const pollMs = 2000

/** Child surfaces share status; background work lives in native storage. */
export function useLyricsAlignment(key: Ref<string>, eligible: Ref<LyricsQuery | undefined>, observers: Ref<number>) {
  const result = shallowRef<{ key: string; status: AlignmentStatus | null }>()
  const pending = ref(false)
  const failed = ref(false)
  const settled = computed(() => result.value?.key === key.value || failed.value)
  const status = computed(() => result.value?.key === key.value ? result.value.status : null)
  const canStart = computed(() => Boolean(status.value?.available && status.value.configured && !status.value.error && !status.value.state))
  const canOpen = computed(() => canStart.value || Boolean(status.value?.available && status.value.state) || failed.value)
  let generation = 0
  let timer: ReturnType<typeof setTimeout> | undefined
  let disposed = false

  function invalidate() {
    clearTimeout(timer)
    generation++
  }

  function current(token: number, originalKey: string) {
    return !disposed && generation === token && originalKey === key.value
  }

  async function request(action: AlignmentAction | 'status') {
    const query = eligible.value
    if (!query?.recording_id || !isTauri()) return
    invalidate()
    const token = generation
    const originalKey = key.value
    if (action !== 'status') pending.value = true
    failed.value = false
    try {
      const value = await alignmentRequest(action, query)
      if (!current(token, originalKey)) return
      result.value = { key: originalKey, status: value }
    } catch {
      if (!current(token, originalKey)) return
      failed.value = true
    } finally {
      if (current(token, originalKey)) {
        pending.value = false
        if (observers.value && (status.value?.state === 'queued' || status.value?.state === 'running') && !failed.value)
          timer = setTimeout(() => void request('status'), pollMs)
      }
    }
  }

  watch([key, () => !!eligible.value, () => observers.value > 0], ([nextKey, query, observing], old) => {
    if (!query || old?.[0] !== nextKey) result.value = undefined
    invalidate()
    pending.value = false
    failed.value = false
    if (query && observing) void request('status')
  }, { immediate: true })

  if (getCurrentScope()) onScopeDispose(() => {
    disposed = true
    invalidate()
  })

  function act(action: AlignmentAction) {
    if (!pending.value) void request(action)
  }

  return { status, settled, pending, failed, canStart, canOpen, act, refresh: () => void request('status') }
}

export type LyricsAlignment = ReturnType<typeof useLyricsAlignment>
