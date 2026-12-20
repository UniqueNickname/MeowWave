import type { ArtworkAdminState } from '../../../shared/platform'
import { computed, onScopeDispose, ref, shallowRef } from 'vue'
import { artworkFileLimit, changeArtwork, invalidateArtworkChoice, readArtworkOptions, readArtworkOverride, readArtworkUpload, uploadArtwork } from '../../../shared/platform'

export function useRecordingCover(id?: string) {
  const staged = shallowRef<{ file: File; data: string; preview: string }>()
  const current = ref<{ state: ArtworkAdminState; artwork: string | null }>()
  const removing = ref(false)
  const reading = ref(false)
  const loading = ref(!!id)
  const issue = ref<'invalidFile' | 'uploadError'>()
  let generation = 0
  onScopeDispose(() => { generation++ })
  const target = (id: string) => ({ kind: 'recording' as const, id })
  const savedCover = computed(() => !!current.value?.state.selected && !removing.value)
  const image = computed(() => staged.value?.preview ?? (savedCover.value ? current.value?.artwork : null))
  const changed = computed(() => !!staged.value || removing.value)
  const artworkLoadFailed = ref(false)

  async function load() {
    if (!id) return
    const stamp = generation
    try {
      const state = await readArtworkOptions(target(id))
      const artwork = state.selected ? await readArtworkOverride(target(id), false, false).then(r => r.artwork).catch(() => null) : null
      if (stamp === generation) current.value = { state, artwork }
    } catch {
      if (stamp === generation) artworkLoadFailed.value = true
    } finally {
      loading.value = false
    }
  }

  async function choose(files: File[]) {
    const file = files[0]
    if (files.length !== 1 || !file || file.size < 1 || file.size > artworkFileLimit || !['image/png', 'image/jpeg', 'image/webp'].includes(file.type)) {
      issue.value = 'invalidFile'
      return
    }
    const stamp = ++generation
    reading.value = true
    issue.value = undefined
    try {
      const data = await readArtworkUpload(file)
      const preview = `data:${file.type};base64,${data}`
      const decoded = new Image()
      decoded.src = preview
      await decoded.decode()
      if (stamp === generation) staged.value = { file, data, preview }
    } catch {
      if (stamp === generation) issue.value = 'invalidFile'
    } finally {
      if (stamp === generation) reading.value = false
    }
  }

  function clear() {
    if (staged.value) staged.value = undefined
    else removing.value = true
    issue.value = undefined
  }

  async function save(id: string) {
    const destination = target(id)
    if (staged.value) {
      const state = await readArtworkOptions(destination)
      await uploadArtwork(destination, state.revision, staged.value.data, crypto.randomUUID())
    } else if (removing.value && current.value?.state.selected) {
      await changeArtwork(destination, current.value.state.revision, { operation: 'reset' }, crypto.randomUUID())
    }
    invalidateArtworkChoice(destination)
  }

  return { staged, image, savedCover, changed, removing, reading, loading, issue, artworkLoadFailed, load, choose, clear, save }
}
