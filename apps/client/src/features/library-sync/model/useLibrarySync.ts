import { onMounted, onScopeDispose, watch } from 'vue'
import { requiresProfileRefresh, updateLibrarySnapshot } from '../../../shared/platform'

const retryable = new Set(['SERVER_UNREACHABLE', 'SERVICE_UNAVAILABLE', 'RATE_LIMIT_EXCEEDED'])
const maxBackoff = 60_000
const pollInterval = 30_000
const maxTimer = 2_147_483_647

function failure(error: unknown) {
  if (typeof error === 'object' && error && 'code' in error) {
    const seconds = 'retry_after_seconds' in error ? error.retry_after_seconds : 0
    return {
      code: error.code,
      delay: typeof seconds === 'number' && Number.isSafeInteger(seconds) && seconds >= 0
        ? seconds * 1000
        : 0,
    }
  }
  return { code: error, delay: 0 }
}

export function useLibrarySync(profile: () => string | null, onExpired: () => void, onPublished: () => void) {
  let generation = 0
  let operationId: string | undefined
  let inFlight: { generation: number; promise: Promise<void> } | undefined
  let timer: ReturnType<typeof setTimeout> | undefined
  let attempts = 0
  let retryAfter = 0
  let lastError: unknown
  let accessDenied = false
  let reauthRequired = false

  function cancelTimer() {
    clearTimeout(timer)
    timer = undefined
  }

  function schedule(delay: number) {
    cancelTimer()
    if (navigator.onLine) timer = setTimeout(wake, Math.min(delay, maxTimer))
  }

  function update(): Promise<void> {
    if (!profile()) return Promise.reject(new Error('No active account'))
    const current = generation
    if (inFlight) {
      if (inFlight.generation === current) return inFlight.promise
      const resume = () => current === generation ? update() : undefined
      return inFlight.promise.then(resume, resume)
    }
    const remaining = retryAfter - Date.now()
    if (remaining > 0) {
      schedule(remaining)
      return Promise.reject(lastError)
    }
    cancelTimer()
    operationId ??= crypto.randomUUID()
    const promise = updateLibrarySnapshot(operationId).then(() => {
      if (current !== generation) return
      operationId = undefined
      attempts = 0
      retryAfter = 0
      accessDenied = false
      reauthRequired = false
      onPublished()
      schedule(pollInterval)
    }).catch((error: unknown) => {
      if (current === generation) {
        const { code, delay } = failure(error)
        if (code === 'OUTBOX_CONFLICT') {
          onPublished()
          schedule(pollInterval)
        }
        if (typeof code === 'string' && retryable.has(code)) {
          lastError = error
          retryAfter = Date.now() + delay
          const backoff = Math.min(maxBackoff, 1000 * 2 ** attempts * (0.8 + Math.random() * 0.4))
          attempts = Math.min(attempts + 1, 7)
          schedule(Math.max(backoff, delay))
        } else {
          attempts = 0
          reauthRequired = code === 'AUTH_REAUTH_REQUIRED'
          accessDenied = requiresProfileRefresh(code) || code === 'AUTH_FORBIDDEN'
          if (requiresProfileRefresh(code)) onExpired()
        }
      }
      throw error
    }).finally(() => {
      inFlight = undefined
    })
    inFlight = { generation: current, promise }
    return promise
  }

  function wake() {
    if (!profile() || !navigator.onLine) return
    if (reauthRequired) onExpired()
    else if (!accessDenied) void update().catch(() => {})
  }

  function onVisibilityChange() {
    if (document.visibilityState === 'visible') wake()
  }

  watch(profile, () => {
    generation++
    cancelTimer()
    operationId = undefined
    attempts = 0
    retryAfter = 0
    accessDenied = false
    reauthRequired = false
    if (profile()) schedule(pollInterval)
  }, { flush: 'sync' })

  onMounted(() => {
    window.addEventListener('online', wake)
    window.addEventListener('offline', cancelTimer)
    document.addEventListener('visibilitychange', onVisibilityChange)
  })
  onScopeDispose(() => {
    generation++
    cancelTimer()
    window.removeEventListener('online', wake)
    window.removeEventListener('offline', cancelTimer)
    document.removeEventListener('visibilitychange', onVisibilityChange)
  })
  return update
}
