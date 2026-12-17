import type { AudioSnapshot } from '../../../shared/platform'
import { computed, onScopeDispose, ref, shallowRef, watch } from 'vue'

interface Intent { value: number; immediate: boolean }
interface Options {
  profile: () => string
  write: (value: number) => Promise<AudioSnapshot>
  failed: (reason: unknown) => void
}

// At most one write in flight and one replacement, even while dragging.
const interval = 32

export function usePlayerVolume(options: Options) {
  const confirmed = ref(1)
  const pending = shallowRef<Intent>()
  const value = computed(() => pending.value?.value ?? confirmed.value)
  let revision = 0
  let session = 0
  let readOrder = 0
  let acceptedRead = 0
  let lastSent = Number.NEGATIVE_INFINITY
  let timer: ReturnType<typeof setTimeout> | undefined
  let writing = false
  let disposed = false

  async function sample<T extends AudioSnapshot | null>(read: () => Promise<T>): Promise<T> {
    const token = revision
    const order = ++readOrder
    const next = await read()
    if (next && !disposed && token === revision && !pending.value && order > acceptedRead) {
      confirmed.value = next.volume
      acceptedRead = order
    }
    return next
  }

  function cancelTimer() {
    clearTimeout(timer)
    timer = undefined
  }

  async function write(intent: Intent) {
    const owner = session
    writing = true
    lastSent = performance.now()
    const current = () => !disposed && owner === session
    try {
      const response = await options.write(intent.value)
      if (current()) confirmed.value = response.volume
    } catch (reason) {
      if (current() && pending.value === intent) options.failed(reason)
    } finally {
      writing = false
      if (current()) {
        // Samples taken before acknowledgement may still be in flight.
        revision++
        if (pending.value === intent) pending.value = undefined
      }
      drain()
    }
  }

  function drain() {
    cancelTimer()
    const intent = pending.value
    if (!intent || writing || disposed) return
    const delay = lastSent + interval - performance.now()
    if (intent.immediate || delay <= 0) void write(intent)
    else timer = setTimeout(drain, Math.ceil(delay))
  }

  function set(input: number, immediate = false) {
    if (disposed || !Number.isFinite(input)) return
    const next = Math.min(1, Math.max(0, input))
    const intent = pending.value
    if (intent?.value === next) {
      if (immediate) flush()
      return
    }
    if (!intent && confirmed.value === next) return
    revision++
    pending.value = { value: next, immediate }
    drain()
  }

  function flush() {
    if (pending.value) pending.value.immediate = true
    drain()
  }

  function reset() {
    revision++
    session++
    pending.value = undefined
    confirmed.value = 1
    lastSent = Number.NEGATIVE_INFINITY
    cancelTimer()
  }

  function dispose() {
    if (disposed) return
    disposed = true
    reset()
  }

  watch(options.profile, reset, { flush: 'sync' })
  onScopeDispose(dispose)
  return { value, set, flush, dispose, sample }
}
