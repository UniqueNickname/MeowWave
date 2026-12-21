import type { Ref } from 'vue'
import type { LyricsQuery, LyricsText } from './types'
import { isTauri } from '@tauri-apps/api/core'
import { computed, getCurrentScope, onScopeDispose, ref, shallowRef, watch } from 'vue'
import { invoke } from '../../../shared/platform'

export interface LyricsEditTarget {
  query: LyricsQuery & { recording_id: string }
  variantId: string
  original: LyricsText
}

export interface LyricsEditStatus {
  eligible: boolean
  revision: number
  offset_ms: number
  locked: boolean
  lines?: string[]
  sync?: 'local' | 'pending' | 'synced'
  error?: string
}

type Intent = { action: 'shift'; delta_ms: -100 | 100 }
  | { action: 'reset' | 'rollback' }
  | { action: 'save'; lines: string[]; revision: number }

function editRequest(target: LyricsEditTarget, action: 'status' | Intent['action'], revision?: number, values: object = {}) {
  const { recording_id, preference_id: _, ...query } = target.query
  return invoke<LyricsEditStatus | null>('lyrics_edit', {
    request: { action, recording_id, query, variant_id: target.variantId, expected_revision: revision, ...values },
  })
}

const lineBreak = /[\r\n]/u

function validStatus(value: LyricsEditStatus | null, target: LyricsEditTarget) {
  if (!value || typeof value.eligible !== 'boolean' || !Number.isSafeInteger(value.revision)
    || value.revision < 0 || !Number.isSafeInteger(value.offset_ms) || typeof value.locked !== 'boolean')
    return null
  if (value.lines && (!value.eligible || value.lines.length !== target.original.lines.length
    || value.lines.some(line => typeof line !== 'string' || lineBreak.test(line))))
    return null
  return value
}

/** Native revisions are authoritative; non-persistent sources stay in memory. */
export function useLyricsEdit(scope: Ref<string>, target: Ref<LyricsEditTarget | undefined>, observing: Ref<number>) {
  const createState = () => ({
    status: null as LyricsEditStatus | null,
    intents: [] as Intent[],
    sessionOffset: 0,
  })
  const state = shallowRef(createState())
  const status = computed(() => state.value.status)
  const error = ref<'conflict' | 'unavailable' | null>(null)
  const loading = ref(false)
  const intents = computed(() => state.value.intents)
  const eligible = computed(() => status.value?.eligible === true)
  const offset = computed(() => {
    const { status, sessionOffset, intents } = state.value
    let value = status?.eligible ? status.offset_ms : sessionOffset
    for (const intent of intents) {
      if (intent.action === 'shift') value += intent.delta_ms
      else if (intent.action === 'reset' || intent.action === 'rollback') value = 0
    }
    return value
  })
  const saving = computed(() => intents.value.length > 0)
  let generation = 0
  let read: Promise<void> | undefined
  let settled = false
  let processing = false

  function refresh(): Promise<void> {
    if (read) return read
    const input = target.value
    if (!input || !isTauri()) return Promise.resolve()
    const token = generation
    loading.value = true
    read = (async () => {
      try {
        const stored = validStatus(await editRequest(input, 'status'), input)
        if (token === generation) state.value = { ...state.value, status: stored }
      } catch {
        // Transport failure is not permission to overwrite a native revision.
        if (token === generation) error.value ??= 'unavailable'
      } finally {
        if (token === generation) {
          loading.value = false
          settled = true
          read = undefined
        }
      }
    })()
    return read
  }

  function invalidate() {
    generation++
    read = undefined
    settled = false
    processing = false
    loading.value = false
    state.value = createState()
    error.value = null
  }

  watch(scope, invalidate, { flush: 'sync' })
  watch([scope, () => observing.value > 0], ([, visible]) => {
    if (visible && !processing) void refresh()
  }, { immediate: true })
  if (getCurrentScope()) onScopeDispose(invalidate)

  function applySession(intent: Intent, dequeue = false) {
    const { sessionOffset, intents } = state.value
    const next = intent.action === 'shift' ? sessionOffset + intent.delta_ms
      : intent.action === 'reset' ? 0 : sessionOffset
    state.value = { ...state.value, sessionOffset: next, intents: dequeue ? intents.slice(1) : intents }
  }

  async function drain(input: LyricsEditTarget) {
    if (processing) return
    processing = true
    const token = generation
    try {
      if (!settled) await refresh()
      while (intents.value.length) {
        if (token !== generation) return
        const intent = intents.value[0]!
        const previous = status.value
        if (!previous?.eligible) {
          applySession(intent, true)
          continue
        }
        if (intent.action === 'save' && intent.revision !== previous.revision) {
          error.value = 'conflict'
          state.value = { ...state.value, intents: [] }
          await refresh()
          return
        }
        const values = intent.action === 'shift' ? { delta_ms: intent.delta_ms }
          : intent.action === 'save' ? { lines: intent.lines } : {}
        try {
          const next = validStatus(await editRequest(input, intent.action, previous.revision, values), input)
          if (token !== generation) return
          if (!next?.eligible || next.error) throw new Error(next?.error ?? 'UNAVAILABLE')
          // Commit the native revision and remove its optimistic operation
          // together: synchronous timing watchers must never see both offsets.
          state.value = { status: next, intents: intents.value.slice(1), sessionOffset: 0 }
        } catch (failure) {
          if (token !== generation) return
          const message = failure instanceof Error ? failure.message : String(failure)
          error.value = message === 'REVISION_CONFLICT' ? 'conflict' : 'unavailable'
          state.value = { ...state.value, intents: [] }
          await refresh()
          return
        }
      }
    } finally {
      if (token === generation) {
        processing = false
        if (intents.value.length) void drain(input)
      }
    }
  }

  function act(intent: Intent) {
    const input = target.value
    if (!input || !isTauri() || (settled && !status.value?.eligible)) {
      applySession(intent)
      return
    }
    error.value = null
    state.value = { ...state.value, intents: [...intents.value, intent] }
    void drain(input)
  }

  return { status, eligible, offset, error, loading, saving, act, scope }
}

export type LyricsEdit = ReturnType<typeof useLyricsEdit>
