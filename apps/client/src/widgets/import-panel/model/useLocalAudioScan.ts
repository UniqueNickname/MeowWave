import type { ScanPage } from '../../../shared/platform'
import { computed, onMounted, onScopeDispose, ref, shallowRef } from 'vue'
import { localAudioScan } from '../../../shared/platform'

const PAGE = 50
type ErrorKey = 'unavailable' | 'busy' | 'selectionLimit'
function errorKey(reason: unknown): ErrorKey {
  const code = typeof reason === 'object' && reason && 'code' in reason ? reason.code : reason
  if (code === 'AUDIO_SCAN_SELECTION_LIMIT') return 'selectionLimit'
  return code === 'AUDIO_SCAN_BUSY' ? 'busy' : 'unavailable'
}

export function useLocalAudioScan() {
  const snapshot = shallowRef<ScanPage>()
  const issue = ref<ErrorKey>()
  const picking = ref(false)
  const stopping = ref(false)
  const loading = ref(false)
  const id = ref<string>()
  const working = computed(() => !!id.value && !!snapshot.value && !snapshot.value.end && !issue.value)
  let generation = 0
  let timer: ReturnType<typeof setTimeout> | undefined

  async function page(offset: number) {
    const active = id.value
    if (!active || loading.value) return
    const stamp = generation
    clearTimeout(timer)
    loading.value = true
    try {
      const response = await localAudioScan({ operation: 'page', id: active, offset })
      if (stamp !== generation) return
      if (response.kind !== 'page') throw new Error('Invalid scan page')
      snapshot.value = response
      issue.value = undefined
      if (!response.end) timer = setTimeout(() => { void page(response.offset) }, 500)
      else stopping.value = false
    } catch (reason) {
      if (stamp === generation) {
        issue.value = errorKey(reason)
        stopping.value = false
      }
    } finally {
      if (stamp === generation) loading.value = false
    }
  }

  async function pick(selection: 'files' | 'folders') {
    if (picking.value || working.value) return
    const stamp = ++generation
    picking.value = true
    issue.value = undefined
    clearTimeout(timer)
    try {
      const result = await localAudioScan({ operation: 'pick', selection })
      if (stamp !== generation) {
        if (result.kind === 'started') void localAudioScan({ operation: 'cancel', id: result.id }).catch(() => {})
        return
      }
      if (result.kind !== 'started') return
      id.value = result.id
      snapshot.value = { kind: 'page', items: [], total: 0, offset: 0, end: null }
      await page(0)
    } catch (reason) {
      if (stamp === generation) issue.value = errorKey(reason)
    } finally {
      if (stamp === generation) picking.value = false
    }
  }

  async function cancel() {
    if (!id.value || stopping.value) return
    stopping.value = true
    try {
      await localAudioScan({ operation: 'cancel', id: id.value })
      await page(snapshot.value?.offset ?? 0)
    } catch (reason) {
      issue.value = errorKey(reason)
      stopping.value = false
    }
  }

  onMounted(async () => {
    const stamp = generation
    try {
      const result = await localAudioScan({ operation: 'resume' })
      if (stamp !== generation || result.kind !== 'started') return
      id.value = result.id
      await page(0)
    } catch {
      // A previous scan is optional. A new explicit picker still reports errors.
    }
  })

  onScopeDispose(() => {
    generation++
    clearTimeout(timer)
    if (working.value && id.value) void localAudioScan({ operation: 'cancel', id: id.value }).catch(() => {})
  })
  const previous = () => page(Math.max(0, (snapshot.value?.offset ?? 0) - PAGE))
  const next = () => page((snapshot.value?.offset ?? 0) + PAGE)
  return { id, snapshot, issue, picking, stopping, working, loading, pick, cancel, previous, next, pageSize: PAGE }
}
