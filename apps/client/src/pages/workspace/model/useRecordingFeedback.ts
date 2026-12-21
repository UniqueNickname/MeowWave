import type { Ref } from 'vue'
import type { RecordingFeedbackState, RecordingFeedbackTarget } from '../../../shared/platform/recommendations'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { importDiscoveryRecording } from '../../../shared/platform/discovery'
import { readRecordingFeedback, setRecordingFeedback } from '../../../shared/platform/recommendations'

type Message = 'recommendationLessSaved' | 'recommendationLessUndone' | 'recommendationFeedbackError' | 'recommendationFeedbackReadError'

export function useRecordingFeedback(
  target: Ref<RecordingFeedbackTarget | undefined>,
  notify: (message: Message, success: boolean) => void,
) {
  const state = ref<RecordingFeedbackState>()
  const pending = ref(false)
  const readError = ref(false)
  let generation = 0
  const label = computed(() => readError.value
    ? 'recommendationFeedbackRetry'
    : state.value?.active ? 'recommendationLessUndo' : 'recommendationLessLike')

  async function read(selected: RecordingFeedbackTarget, version: number, retry = false) {
    pending.value = true
    try {
      const result = await readRecordingFeedback(selected)
      if (version === generation) {
        state.value = result
        readError.value = false
      }
    } catch {
      if (version === generation) {
        state.value = undefined
        readError.value = true
        if (retry) notify('recommendationFeedbackReadError', false)
      }
    } finally {
      if (version === generation) pending.value = false
    }
  }

  watch(() => {
    const selected = target.value
    return selected ? `${selected.discovery}:${selected.id}` : undefined
  }, () => {
    const version = ++generation
    const selected = target.value
    state.value = undefined
    readError.value = false
    pending.value = false
    if (selected) void read(selected, version)
  }, { immediate: true })

  async function toggle() {
    const selected = target.value
    if (!selected || pending.value) return
    const version = generation
    const current = state.value
    if (!current) {
      // A state read failure must not turn a retry into an implicit write.
      await read(selected, version, true)
      return
    }
    const active = !current.active
    pending.value = true
    try {
      if (active && selected.discovery && !current.recording_id) {
        // Only an explicit click registers exact provider metadata, not audio,
        // favorites, playlist membership, or an inferred recording.
        await importDiscoveryRecording(selected.id)
        if (version !== generation) return
      }
      // Use the provider key again on the server, where authority and ambiguity
      // are rechecked in the same transaction as the feedback write.
      await setRecordingFeedback(selected, active)
      if (version === generation) {
        const next = await readRecordingFeedback(selected).catch(() => ({ ...current, active }))
        if (version === generation) {
          state.value = next
          notify(active ? 'recommendationLessSaved' : 'recommendationLessUndone', true)
        }
      }
    } catch {
      if (version === generation) notify('recommendationFeedbackError', false)
    } finally {
      if (version === generation) pending.value = false
    }
  }

  onScopeDispose(() => { generation++ })
  return { pending, label, toggle }
}
