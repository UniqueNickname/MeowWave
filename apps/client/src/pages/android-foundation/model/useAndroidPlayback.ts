import type { AndroidPlaybackControl, AndroidPlaybackSnapshot, AndroidPlaybackSource } from '../../../shared/platform'
import { onMounted, onUnmounted, ref } from 'vue'
import { androidPlayback } from '../../../shared/platform'

const messages: Record<string, string> = {
  STORAGE_AUDIO_NOT_READY: 'androidPlayer.notReady',
  STORAGE_AUDIO_INVALID: 'androidPlayer.invalidAudio',
  STORAGE_AUDIO_CHANGED: 'androidPlayer.changedAudio',
  STORAGE_UNAVAILABLE: 'androidPlayer.storageUnavailable',
  STORAGE_TICKET_REJECTED: 'androidPlayer.storageUnavailable',
  SERVER_UNREACHABLE: 'androidPlayer.storageUnavailable',
  AUTH_SESSION_EXPIRED: 'authExpired',
  AUDIO_QUEUE_EMPTY: 'androidPlayer.empty',
  AUDIO_HISTORY_UNAVAILABLE: 'androidPlayer.historyUnavailable',
  AUDIO_LOCAL_CORRUPT: 'androidPlayer.invalidAudio',
  AUDIO_CHECKPOINT_UNAVAILABLE: 'androidPlayer.checkpointUnavailable',
  AUDIO_CHECKPOINT_INVALID: 'androidPlayer.checkpointUnavailable',
}

export function playbackError(code: unknown) {
  const value = typeof code === 'string' ? code : code instanceof Error ? code.message : ''
  return messages[value] ?? 'androidPlayer.failed'
}

export function useAndroidPlayback() {
  const snapshot = ref<AndroidPlaybackSnapshot>()
  const error = ref('')
  const busy = ref(false)
  let timer: ReturnType<typeof setTimeout> | undefined
  let alive = true
  let reading = false
  let revision = 0

  function schedule() {
    clearTimeout(timer)
    if (alive && !document.hidden) timer = setTimeout(() => { void refresh() }, 1000)
  }

  async function refresh() {
    if (!alive || document.hidden || reading || busy.value) {
      schedule()
      return
    }
    reading = true
    const requested = revision
    try {
      const result = await androidPlayback.snapshot(0, 20)
      if (alive && requested === revision) snapshot.value = result
    } catch (reason) {
      if (alive && requested === revision && !snapshot.value) error.value = playbackError(reason)
    } finally {
      reading = false
      schedule()
    }
  }

  async function run(action: () => Promise<AndroidPlaybackSnapshot>) {
    if (!alive || busy.value) return
    revision++
    busy.value = true
    error.value = ''
    try {
      const result = await action()
      if (alive) snapshot.value = result
    } catch (reason) {
      if (alive) error.value = playbackError(reason)
    } finally {
      busy.value = false
      schedule()
    }
  }

  function visibility() {
    if (document.hidden) clearTimeout(timer)
    else void refresh()
  }

  onMounted(() => {
    document.addEventListener('visibilitychange', visibility)
    void refresh()
  })
  onUnmounted(() => {
    alive = false
    clearTimeout(timer)
    document.removeEventListener('visibilitychange', visibility)
  })
  return {
    snapshot, error, busy, refresh,
    queue: (source: AndroidPlaybackSource, shuffle = false, startRecordingId?: string) => run(() => androidPlayback.queue(source, shuffle, startRecordingId)),
    control: (control: AndroidPlaybackControl) => run(() => androidPlayback.control(control)),
  }
}
