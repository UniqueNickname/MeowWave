import type { AlbumEdition, AlbumState, RecordingAdminState, RecordingCredit, RecordingDraft, RecordingMembership, RecordingPosition, RecordingPreview } from '../../../shared/platform'
import { computed, onScopeDispose, reactive, ref, watch } from 'vue'
import { previewAdminRecording, readAdminAlbum, readAdminRecording, saveAdminRecording } from '../../../shared/platform'

export interface RecordingEditorTarget { id?: string; focusCover?: boolean; releaseId?: string; artists?: { id: string; name: string }[] }
type Issue = 'loadFailed' | 'saveFailed' | 'editionFailed' | 'conflict' | 'invalid' | 'forbidden'
type Explicit = 'unknown' | 'yes' | 'no'
const decimalSeconds = /^\d{1,5}(?:[.,]\d{1,3})?$/
const clockDuration = /^(\d{1,4}):([0-5]\d)([.,]\d{1,3})?$/

const key = (row: RecordingPosition) => `${row.disc}:${row.position}`
const positions = (edition?: RecordingMembership) => edition?.positions.map(({ disc, position }) => ({ disc, position }))
  .sort((a, b) => a.disc - b.disc || a.position - b.position) ?? []

function defaultFields(state?: RecordingAdminState) {
  const e = state?.entity
  return {
    title: e?.title ?? '', duration: '', version: e?.version_kind ?? 'original', aliases: e?.aliases?.join('\n') ?? '',
    explicit: (e?.explicit === true ? 'yes' : e?.explicit === false ? 'no' : 'unknown') as Explicit,
    credits: e?.credits?.map(row => ({ ...row })) ?? [] as RecordingCredit[],
    placements: state?.placements?.map(x => ({ ...x, positions: x.positions.map(p => ({ ...p })) })) ?? [] as RecordingMembership[],
  }
}

function fromAlbum(album: AlbumState<AlbumEdition>): RecordingMembership {
  const end = Math.max(0, ...(album.entity.tracks ?? []).filter(x => x.disc === 1).map(x => x.position))
  return { release_id: album.id, title: album.entity.title, archived: album.archived, revision: album.revision, positions: [{ disc: 1, position: end + 1, locked: false }] }
}

function errorCode(error: unknown) {
  return typeof error === 'string' ? error : typeof error === 'object' && error && 'code' in error ? error.code : undefined
}

export function useRecordingEditor(target: RecordingEditorTarget, saved: (state: RecordingAdminState) => void) {
  const form = reactive(defaultFields())
  const original = ref<RecordingAdminState>()
  const creditNames = ref<Record<string, string>>({})
  const ready = ref(false)
  const loading = ref(false)
  const busy = ref(false)
  const issue = ref<Issue>()
  const review = ref<{ changes: RecordingPreview['changes']; body: RecordingDraft; key: string }>()
  const disabled = computed(() => !ready.value || busy.value || !!review.value || issue.value === 'forbidden')
  let generation = 0
  let retry: { payload: string; key: string } | undefined
  onScopeDispose(() => { generation++ })
  watch(form, () => { if (issue.value === 'invalid' || issue.value === 'conflict') issue.value = undefined })

  function fail(error: unknown, fallback: Issue) {
    const code = errorCode(error)
    issue.value = code === 'SYNC_CONFLICT' ? 'conflict' : code === 'AUTH_FORBIDDEN' ? 'forbidden' : code === 'VALIDATION_FAILED' ? 'invalid' : fallback
  }
  async function load() {
    const stamp = ++generation
    ready.value = false
    loading.value = !!(target.id || target.releaseId)
    issue.value = undefined
    review.value = undefined
    retry = undefined
    try {
      const state = target.id ? await readAdminRecording(target.id) : undefined
      if (stamp !== generation) return
      if (state?.archived) { issue.value = 'forbidden'; return }
      original.value = state
      creditNames.value = state?.credit_names ?? {}
      Object.assign(form, defaultFields(state))
      if (!target.id && target.releaseId) {
        const album = await readAdminAlbum('release', target.releaseId)
        if (stamp !== generation) return
        if (album.archived) { issue.value = 'forbidden'; return }
        form.placements.push(fromAlbum(album))
        const credits = album.entity.credits?.length
          ? album.entity.credits.map(x => ({ id: x.artist_id, name: x.credited_name }))
          : target.artists ?? []
        for (const artist of credits) addCredit(artist.id, artist.name)
      }
      ready.value = true
    } catch (error) {
      if (stamp === generation) fail(error, 'loadFailed')
    } finally {
      if (stamp === generation) loading.value = false
    }
  }

  function addCredit(id: string, title: string) {
    if (form.credits.length >= 50 || form.credits.some(x => x.artist_id === id)) return
    creditNames.value[id] = title
    form.credits.push({ artist_id: id, role: 'credited' })
  }
  function moveCredit(index: number, delta: -1 | 1) {
    const other = index + delta
    if (other < 0 || other >= form.credits.length) return
    const [row] = form.credits.splice(index, 1)
    if (row) form.credits.splice(other, 0, row)
  }
  function addPosition(edition: RecordingMembership) {
    if (edition.positions.length >= 500 || edition.archived) return
    const last = edition.positions.at(-1)
    edition.positions.push({ disc: last?.disc ?? 1, position: (last?.position ?? 0) + 1, locked: false })
  }
  async function addEdition(id: string) {
    if (disabled.value || form.placements.length >= 50 || form.placements.some(x => x.release_id === id)) return
    const stamp = generation
    busy.value = true
    issue.value = undefined
    try {
      const album = await readAdminAlbum('release', id)
      if (stamp === generation) {
        if (album.archived) issue.value = 'editionFailed'
        else form.placements.push(fromAlbum(album))
      }
    } catch (error) {
      if (stamp === generation) fail(error, 'editionFailed')
    } finally {
      if (stamp === generation) busy.value = false
    }
  }

  function expectedDuration() {
    const text = form.duration.trim()
    if (!text || original.value?.entity.duration_ms != null) return null
    const simple = decimalSeconds.test(text)
    const clock = clockDuration.exec(text)
    const seconds = simple ? Number(text.replace(',', '.')) : clock ? Number(clock[1]) * 60 + Number(`${clock[2]}${clock[3] ?? ''}`.replace(',', '.')) : Number.NaN
    const ms = Math.round(seconds * 1000)
    return Number.isFinite(ms) && ms >= 1 && ms <= 86400000 ? ms : undefined
  }

  function draft(): RecordingDraft | undefined {
    if (!form.title.trim() || !form.version.trim() || !form.credits.length
      || form.credits.some(credit => !credit.role.trim())) return
    const duration = expectedDuration()
    if (duration === undefined) return
    const editions = []
    for (const edited of form.placements) {
      const pos = positions(edited)
      const before = positions(original.value?.placements?.find(x => x.release_id === edited.release_id))
      if (JSON.stringify(pos) === JSON.stringify(before)) continue
      if (pos.some(row => [row.disc, row.position].some(v => !Number.isInteger(v) || v <= 0 || v > 65535))
        || new Set(pos.map(key)).size !== pos.length) return
      editions.push({ release_id: edited.release_id, revision: edited.revision, positions: pos })
    }
    const current = original.value
    return {
      current_recording: current && { id: current.id, revision: current.revision },
      recording: {
        title: form.title.trim(), duration_ms: duration, version_kind: form.version.trim(), explicit: form.explicit === 'unknown' ? null : form.explicit === 'yes',
        aliases: form.aliases.split('\n').map(x => x.trim()).filter(Boolean),
        credits: JSON.stringify(form.credits) === JSON.stringify(current?.entity.credits) ? null : form.credits.map(x => ({ ...x, role: x.role.trim() })),
      },
      placements: editions,
    }
  }

  async function preview() {
    if (disabled.value) return
    const body = draft()
    if (!body) { issue.value = 'invalid'; return }
    issue.value = undefined
    const stamp = generation
    busy.value = true
    try {
      const result = await previewAdminRecording(body)
      const payload = JSON.stringify(body)
      if (retry?.payload !== payload) retry = { payload, key: crypto.randomUUID() }
      if (stamp === generation) review.value = { ...result, body, key: retry.key }
    } catch (error) {
      if (stamp === generation) fail(error, 'saveFailed')
    } finally {
      if (stamp === generation) busy.value = false
    }
  }

  async function confirm() {
    if (!review.value || busy.value || issue.value === 'conflict' || issue.value === 'forbidden') return
    const { body, key } = review.value
    const stamp = generation
    busy.value = true
    issue.value = undefined
    try {
      const state = await saveAdminRecording(body, key)
      if (stamp === generation) saved(state)
    } catch (error) {
      if (stamp === generation) fail(error, 'saveFailed')
    } finally {
      if (stamp === generation) busy.value = false
    }
  }
  return { form, original, creditNames, ready, loading, busy, issue, review, disabled, load, addCredit, moveCredit, addEdition, addPosition, preview, confirm }
}
