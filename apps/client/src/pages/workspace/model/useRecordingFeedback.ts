import type { Ref } from 'vue'
import type { RecordingFeedbackState, RecordingFeedbackTarget } from '../../../shared/platform/recommendations'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { importDiscoveryRecording } from '../../../shared/platform/discovery'
import { readRecordingFeedback, setRecordingFeedback } from '../../../shared/platform/recommendations'

type Message = 'recommendationLessSaved' | 'recommendationLessUndone' | 'recommendationFeedbackError' | 'recommendationFeedbackReadError'

type FeedbackTarget = RecordingFeedbackTarget & { downloadSourceId?: string }
type ConfirmedFeedback = RecordingFeedbackState & { target: RecordingFeedbackTarget }

export function useRecordingFeedback(
  target: Ref<FeedbackTarget | undefined>,
  notify: (message: Message, success: boolean) => void,
) {
  const state = ref<ConfirmedFeedback>()
  const pending = ref(false)
  let generation = 0
  const label = computed(() => state.value?.active ? 'recommendationLessUndo' : 'recommendationLessLike')

  async function readExact(selected: FeedbackTarget): Promise<ConfirmedFeedback> {
    const primary = { id: selected.id, discovery: selected.discovery }
    try {
      return { ...await readRecordingFeedback(primary), target: primary }
    } catch (error) {
      // A downloaded row may still point to a local-only, provisional UUID.
      // Do not fall back on auth, network, ambiguity or any other read failure.
      if (error !== 'TRACK_NOT_FOUND' || selected.discovery || !selected.downloadSourceId) throw error
      const exact = { id: selected.downloadSourceId, discovery: true }
      return { ...await readRecordingFeedback(exact), target: exact }
    }
  }

  async function read(selected: FeedbackTarget, version: number, retry = false) {
    pending.value = true
    try {
      const result = await readExact(selected)
      if (version === generation) {
        state.value = result
      }
    } catch {
      if (version === generation) {
        state.value = undefined
        if (retry) notify('recommendationFeedbackReadError', false)
      }
    } finally {
      if (version === generation) pending.value = false
    }
  }

  watch(() => {
    const selected = target.value
    return selected ? `${selected.discovery}:${selected.id}:${selected.downloadSourceId ?? ''}` : undefined
  }, () => {
    const version = ++generation
    const selected = target.value
    state.value = undefined
    pending.value = false
    if (selected) void read(selected, version)
  }, { immediate: true })

  async function toggle() {
    const selected = target.value
    if (!selected || pending.value) return
    const version = generation
    const confirmed = state.value
    if (!confirmed) await read(selected, version, true)
    if (version !== generation) return
    const current = state.value
    // The visible action was Reduce, not Undo. Never remove existing feedback
    // just because a retry found that it was already saved.
    if (!current || (!confirmed && current.active)) return
    const active = !current.active
    const destination = current.target
    pending.value = true
    try {
      if (active && destination.discovery && !current.recording_id) {
        // Only an explicit click registers exact provider metadata, not audio,
        // favorites, playlist membership, or an inferred recording.
        await importDiscoveryRecording(destination.id)
        if (version !== generation) return
      }
      // Use the provider key again on the server, where authority and ambiguity
      // are rechecked in the same transaction as the feedback write.
      await setRecordingFeedback(destination, active)
      if (version === generation) {
        const next = await readRecordingFeedback(destination).catch(() => ({ ...current, active }))
        if (version === generation) {
          state.value = { ...next, target: destination }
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
