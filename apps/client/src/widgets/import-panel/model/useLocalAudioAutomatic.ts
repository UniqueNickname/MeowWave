import type { Ref } from 'vue'
import type { LocalAudioDiagnosticPhase, LocalAudioDiagnosticRow } from '../../../shared/platform'
import type { AudioMatch } from './localAudioMatching'
import { onScopeDispose, ref, watch } from 'vue'
import { localAudioScan, readImportMetadataConfig } from '../../../shared/platform'
import { saveAiDraft } from './localAudioAiDraft'
import { audioChoices } from './localAudioReview'

export interface LocalAudioStart {
  id: string
  revision: number
  offer_to_storage: boolean
}

type Phase = 'idle' | 'analyzing' | 'paused' | 'preparing' | 'noMatches' | 'error'

/** One explicit authorization for analysis and a local copy of verified matches.
 * The native draft/revision and copy queue remain the source of truth. */
export function useLocalAudioAutomatic(
  id: Readonly<Ref<string | undefined>>,
  matches: ReadonlyMap<number, AudioMatch>,
  run: (automatic?: boolean) => Promise<boolean>,
  stop: () => void,
  enqueue: (request: LocalAudioStart) => Promise<boolean>,
  record?: (id: string, rows?: LocalAudioDiagnosticRow[], phase?: LocalAudioDiagnosticPhase) => Promise<void>,
) {
  const enabled = ref(false)
  const loading = ref(true)
  const configError = ref(false)
  const phase = ref<Phase>('idle')
  const storage = ref(false)
  let generation = 0
  let configGeneration = 0

  async function loadConfig() {
    const stamp = ++configGeneration
    loading.value = true
    configError.value = false
    try {
      const config = await readImportMetadataConfig()
      if (stamp === configGeneration) enabled.value = config?.ai_enabled === true
    } catch {
      if (stamp === configGeneration) { enabled.value = false; configError.value = true }
    } finally {
      if (stamp === configGeneration) loading.value = false
    }
  }

  function pause() {
    generation++
    stop()
    phase.value = 'paused'
    if (id.value) void record?.(id.value, undefined, 'paused')
  }

  async function start() {
    const scan = id.value
    if (!scan || !enabled.value || ['analyzing', 'preparing'].includes(phase.value)) return
    const stamp = ++generation
    const offerToStorage = storage.value
    const current = () => stamp === generation && id.value === scan
    phase.value = 'analyzing'
    void record?.(scan, undefined, 'analyzing')
    try {
      let reviewed = await localAudioScan({ operation: 'review', id: scan })
      if (!current()) return
      if (reviewed.kind !== 'review') throw new Error('Review unavailable')
      if (!reviewed.draft.confirmed) {
        const finished = await run(true)
        if (!current()) return
        if (!finished) { phase.value = 'error'; void record?.(scan, undefined, 'analysis_failed'); return }
        phase.value = 'preparing'
        void record?.(scan, undefined, 'preparing')
        await saveAiDraft(scan, Array.from(matches, ([index, match]) => ({ index, match })), current, true)
        if (!current()) return
        reviewed = await localAudioScan({ operation: 'review', id: scan })
        if (!current()) return
        if (reviewed.kind !== 'review') throw new Error('Review unavailable')
        const choices = audioChoices(reviewed.draft)
        if (!choices.count) { phase.value = 'noMatches'; void record?.(scan, undefined, 'no_matches'); return }
        if (choices.repeated.size) throw new Error('Conflicting selections')
        reviewed = await localAudioScan({ operation: 'review_edit', id: scan, revision: reviewed.draft.revision, edit: { kind: 'confirm' } })
      }
      if (!current()) return
      if (reviewed.kind !== 'review' || !reviewed.draft.confirmed?.length) throw new Error('Confirmation unavailable')
      phase.value = 'preparing'
      void record?.(scan, undefined, 'preparing')
      const ok = await enqueue({ id: scan, revision: reviewed.draft.revision, offer_to_storage: offerToStorage })
      if (current()) {
        phase.value = ok ? 'idle' : 'error'
        void record?.(scan, undefined, ok ? 'import_queued' : 'import_error')
      }
    } catch {
      if (current()) {
        phase.value = 'error'
        void record?.(scan, undefined, 'analysis_failed')
      }
    }
  }

  watch(id, () => {
    generation++
    phase.value = 'idle'
    storage.value = false
    if (id.value) void loadConfig()
  }, { immediate: true })
  onScopeDispose(() => { generation++; configGeneration++ })
  return { enabled, loading, configError, loadConfig, phase, storage, start, pause }
}
