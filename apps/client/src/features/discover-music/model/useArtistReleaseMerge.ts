import type { Ref } from 'vue'
import { computed, onScopeDispose, ref, shallowRef, watch } from 'vue'
import { invoke } from '../../../shared/platform'

type ReleasePair = [string, string]
export interface MergeRelease {
  id: string
  title: string
  subtitle?: string
  artwork?: string | null
}
export interface PreviewRelease {
  release_id: string
  title: string
  release_type?: string | null
  release_date?: string | null
  artwork?: string | null
  provider?: string | null
}
interface Preview {
  release_ids: ReleasePair
  options: [PreviewRelease, PreviewRelease]
  revision: number
  preview_fingerprint: string
}
interface Confirmation {
  release_ids: ReleasePair
  retained_title_release_id: string
  revision: number
}
interface Pair {
  source: MergeRelease
  target: MergeRelease
}

function exactPair(expected: ReleasePair, returned?: string[]) {
  return Array.isArray(returned) && returned.length === 2 && returned[0] !== returned[1]
    && expected.every(id => returned.includes(id))
}

export function useArtistReleaseMerge(artist: Ref<string | undefined>, saved: () => void) {
  const editing = ref(false)
  const source = shallowRef<MergeRelease>()
  const dragging = ref<string>()
  const pair = shallowRef<Pair>()
  const preview = shallowRef<Preview>()
  const choices = computed(() => {
    const ordered = pair.value
    const options = preview.value?.options
    if (!ordered || !options) return []
    const orderedIds = [ordered.source.id, ordered.target.id]
    return orderedIds.flatMap(id => options.find(option => option.release_id === id) ?? [])
  })
  const retained = ref<string>()
  const loading = ref(false)
  const saving = ref(false)
  const error = ref<'preview' | 'confirm' | 'stale'>()
  const confirmKey = ref<string>()
  let version = 0
  function resetDialog() {
    ++version
    pair.value = preview.value = retained.value = error.value = confirmKey.value = undefined
    loading.value = saving.value = false
  }
  function stop() {
    resetDialog()
    editing.value = false
    source.value = dragging.value = undefined
  }
  watch(artist, stop, { flush: 'sync' })
  onScopeDispose(stop)

  function toggle() {
    if (saving.value) return
    if (editing.value) stop()
    else if (artist.value) editing.value = true
  }

  async function loadPreview(selection: Pair) {
    const artistId = artist.value
    if (!artistId || !editing.value) return
    const token = ++version
    pair.value = selection
    preview.value = retained.value = error.value = confirmKey.value = undefined
    loading.value = true
    const ids: ReleasePair = [selection.source.id, selection.target.id]
    try {
      const result = await invoke<Preview>('catalog_release_equivalence', {
        request: { operation: 'preview', artist_id: artistId, release_ids: ids },
      })
      if (token !== version) return
      if (!result || !exactPair(ids, result.release_ids)
        || !Number.isSafeInteger(result.revision) || result.revision < 0
        || typeof result.preview_fingerprint !== 'string' || !result.preview_fingerprint
        || !Array.isArray(result.options) || !exactPair(ids, result.options.map(option => option.release_id))
        || result.options.some(option => typeof option.title !== 'string' || !option.title.trim())) {
        throw new Error('INVALID_MERGE_PREVIEW')
      }
      preview.value = result
      retained.value = selection.target.id
      confirmKey.value = crypto.randomUUID()
    } catch {
      if (token === version) error.value = 'preview'
    } finally {
      if (token === version) loading.value = false
    }
  }

  function pick(release: MergeRelease) {
    if (!editing.value || pair.value) return
    if (!source.value) source.value = release
    else if (source.value.id === release.id) source.value = undefined
    else void loadPreview({ source: source.value, target: release })
  }

  function startDrag(event: DragEvent, release: MergeRelease) {
    if (!editing.value || pair.value || !event.dataTransfer) {
      event.preventDefault()
      return
    }
    source.value = release
    dragging.value = release.id
    event.dataTransfer.effectAllowed = 'move'
    event.dataTransfer.setData('application/x-meowwave-release', release.id)
  }
  function dragOver(event: DragEvent, release: MergeRelease) {
    if (dragging.value && dragging.value !== release.id && !pair.value) {
      event.preventDefault()
      if (event.dataTransfer) event.dataTransfer.dropEffect = 'move'
    }
  }
  function drop(event: DragEvent, release: MergeRelease) {
    if (!dragging.value || !source.value || release.id === dragging.value || pair.value) return
    event.preventDefault()
    const selected = source.value
    dragging.value = undefined
    void loadPreview({ source: selected, target: release })
  }
  function close() {
    if (saving.value) return
    resetDialog()
    source.value = undefined
  }
  function retryPreview() {
    if (pair.value && !loading.value && !saving.value) void loadPreview(pair.value)
  }

  async function confirm() {
    const artistId = artist.value
    const reviewed = preview.value
    const titleId = retained.value
    const requestId = confirmKey.value
    if (!artistId || !reviewed || !titleId || !requestId || saving.value || error.value === 'stale') return
    const token = version
    saving.value = true
    error.value = undefined
    try {
      const result = await invoke<Confirmation>('catalog_release_equivalence', {
        request: {
          operation: 'confirm', artist_id: artistId, release_ids: reviewed.release_ids,
          expected_revision: reviewed.revision, retained_title_release_id: titleId,
          preview_fingerprint: reviewed.preview_fingerprint, request_id: requestId,
        },
      })
      if (token !== version) return
      if (!result || !exactPair(reviewed.release_ids, result.release_ids)
        || result.retained_title_release_id !== titleId || !Number.isSafeInteger(result.revision)
        || result.revision <= reviewed.revision) {
        throw new Error('INVALID_MERGE_CONFIRMATION')
      }
      stop()
      saved()
    } catch (failure) {
      if (token !== version) return
      const code = failure instanceof Error ? failure.message : String(failure)
      error.value = code === 'SYNC_CONFLICT' || code === 'VALIDATION_FAILED' ? 'stale' : 'confirm'
    } finally {
      if (token === version) saving.value = false
    }
  }

  return { editing, source, dragging, pair, choices, retained, loading, saving, error, toggle, pick, startDrag, dragOver, drop, close, retryPreview, confirm }
}

export type ArtistReleaseMerge = ReturnType<typeof useArtistReleaseMerge>
