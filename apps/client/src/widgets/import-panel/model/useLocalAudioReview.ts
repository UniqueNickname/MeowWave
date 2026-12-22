import type { Ref } from 'vue'
import type { AudioReviewDraft, AudioReviewEdit, AudioReviewFlag, ScanRow } from '../../../shared/platform'
import type { AudioMatch } from './localAudioMatching'
import type { AudioReviewFilter } from './localAudioReview'
import { computed, onScopeDispose, ref, shallowRef, watch } from 'vue'
import { localAudioScan } from '../../../shared/platform'
import { audioChoices, reviewGroups } from './localAudioReview'

const PAGE = 20
type ReviewIssue = 'load' | 'rows' | 'save' | 'conflict'

export function useLocalAudioReview(id: Readonly<Ref<string | undefined>>, matches: ReadonlyMap<number, AudioMatch>, ready: Ref<boolean>) {
  const draft = shallowRef<AudioReviewDraft>()
  const flags = shallowRef<AudioReviewFlag[]>([])
  const rows = shallowRef<{ index: number; row: ScanRow }[]>([])
  const filter = ref<AudioReviewFilter>('all')
  const page = ref(0)
  const issue = ref<ReviewIssue>()
  const saving = ref(false)
  const loading = ref(false)
  let lifetime = 0
  let readRevision = 0
  const groups = computed(() => draft.value && reviewGroups(flags.value, matches, draft.value))
  const choices = computed(() => draft.value && audioChoices(draft.value))
  const visible = computed(() => groups.value?.[filter.value] ?? [])
  const pages = computed(() => Math.max(1, Math.ceil(visible.value.length / PAGE)))
  const indices = computed(() => visible.value.slice(page.value * PAGE, (page.value + 1) * PAGE))
  // Don't query again when a batch label changes but the current page doesn't.
  const pageKey = computed(() => indices.value.join(','))

  function receive(result: Awaited<ReturnType<typeof localAudioScan>>) {
    if (result.kind !== 'review') throw new Error('Invalid review response')
    flags.value = result.rows
    draft.value = result.draft
  }

  async function load() {
    const scan = id.value
    const stamp = lifetime
    if (!scan || !ready.value) return
    issue.value = undefined
    try {
      const result = await localAudioScan({ operation: 'review', id: scan })
      if (stamp === lifetime) receive(result)
    } catch {
      if (stamp === lifetime) issue.value = 'load'
    }
  }

  async function readPage() {
    const scan = id.value
    const stamp = ++readRevision
    const requested = indices.value
    rows.value = []
    loading.value = !!requested.length
    if (!scan || !requested.length) return
    if (issue.value === 'rows') issue.value = undefined
    try {
      const result = await localAudioScan({ operation: 'review_rows', id: scan, indices: requested })
      if (stamp !== readRevision) return
      if (result.kind !== 'review_rows' || result.items.length !== requested.length) throw new Error('Invalid review page')
      rows.value = requested.map((index, position) => ({ index, row: result.items[position]! }))
    } catch {
      if (stamp === readRevision) issue.value = 'rows'
    } finally {
      if (stamp === readRevision) loading.value = false
    }
  }

  async function edit(change: AudioReviewEdit) {
    const scan = id.value
    const saved = draft.value
    if (!scan || !saved || saving.value) return false
    const stamp = lifetime
    saving.value = true
    issue.value = undefined
    try {
      const result = await localAudioScan({ operation: 'review_edit', id: scan, revision: saved.revision, edit: change })
      if (stamp !== lifetime) return false
      receive(result)
      return true
    } catch (reason) {
      if (stamp !== lifetime) return false
      if (reason === 'AUDIO_REVIEW_CONFLICT' || (typeof reason === 'object' && reason && 'code' in reason && reason.code === 'AUDIO_REVIEW_CONFLICT')) {
        await load()
        if (stamp === lifetime && !issue.value) issue.value = 'conflict'
      } else {
        issue.value = 'save'
      }
      return false
    } finally {
      if (stamp === lifetime) saving.value = false
    }
  }

  function reset() {
    lifetime++
    readRevision++
    draft.value = undefined
    flags.value = []
    rows.value = []
    filter.value = 'all'
    page.value = 0
    saving.value = false
    loading.value = false
    issue.value = undefined
  }
  watch([id, ready], () => { reset(); void load() }, { immediate: true })
  watch(filter, () => { page.value = 0 }, { flush: 'sync' })
  watch(pages, count => { page.value = Math.min(page.value, count - 1) }, { flush: 'sync' })
  watch(pageKey, () => { void readPage() })
  onScopeDispose(() => { lifetime++; readRevision++ })
  return { draft, flags, groups, choices, rows, visible, filter, page, pages, loading, saving, issue, edit, load, readPage }
}
