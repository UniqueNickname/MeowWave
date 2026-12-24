import type { EffectScope, InjectionKey } from 'vue'
import type { LocalAudioStart } from './useLocalAudioAutomatic'
import { computed, effectScope, inject, onScopeDispose, provide, ref, watch } from 'vue'
import { useLocalAudioDiagnostics } from './localAudioDiagnostics'
import { useLocalAudioAutomatic } from './useLocalAudioAutomatic'
import { useLocalAudioImportQueue } from './useLocalAudioImportQueue'
import { useLocalAudioMatching } from './useLocalAudioMatching'
import { useLocalAudioScan } from './useLocalAudioScan'

function createSession() {
  const scan = useLocalAudioScan()
  const diagnostics = useLocalAudioDiagnostics(scan.id)
  const matching = useLocalAudioMatching(scan.id, scan.snapshot, diagnostics)
  const reviewOpen = ref(false)
  const manualMode = ref(false)
  const details = ref(false)
  const queue = useLocalAudioImportQueue()
  async function startCopy(request: LocalAudioStart) {
    const ok = await queue.act(request)
    if (ok) reviewOpen.value = false
    void diagnostics.record(request.id, undefined, ok ? 'import_queued' : 'import_error')
    return ok
  }
  const automatic = useLocalAudioAutomatic(scan.id, matching.matches, matching.run, matching.stop, startCopy, diagnostics.record)
  const autoBusy = computed(() => automatic.phase.value === 'analyzing' || automatic.phase.value === 'preparing')
  const selectionLocked = computed(() => scan.working.value || scan.picking.value || matching.matching.value
    || autoBusy.value || queue.inFlight.value || !queue.ready.value)
  watch(scan.id, () => { reviewOpen.value = false; manualMode.value = false; details.value = false })
  void scan.resume()
  return { scan, matching, automatic, queue, diagnostics, startCopy, autoBusy, selectionLocked, reviewOpen, manualMode, details }
}

/** One lazy, detached worker per active profile. Navigation only removes its views. */
export function createLocalAudioImportManager() {
  const source = ref<'file' | 'yandex' | 'local'>('yandex')
  let profile: string | null = null
  let scope: EffectScope | undefined
  let session: ReturnType<typeof createSession> | undefined

  function setProfile(key: string | null) {
    if (key === profile) return
    scope?.stop()
    scope = undefined
    session = undefined
    source.value = 'yandex'
    profile = key
  }

  function getSession() {
    if (!profile) throw new Error('Local audio import requires an active profile')
    if (!session) {
      scope = effectScope(true)
      session = scope.run(createSession)!
    }
    return session
  }

  return { source, setProfile, getSession }
}

const sessionKey: InjectionKey<ReturnType<typeof createLocalAudioImportManager>> = Symbol('local-audio-import')

export function provideLocalAudioImport() {
  const manager = createLocalAudioImportManager()
  provide(sessionKey, manager)
  onScopeDispose(() => manager.setProfile(null))
  return manager
}

export function useLocalAudioImport() {
  const manager = inject(sessionKey)
  if (!manager) throw new Error('Local audio import manager unavailable')
  return manager
}
