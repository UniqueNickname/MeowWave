import type { AlbumCredit, AlbumDraft, AlbumEdition, AlbumGroup, AlbumState, AlbumTrackPlacement } from '../../../shared/platform'
import { computed, onScopeDispose, reactive, ref } from 'vue'
import { readAdminAlbum, saveAdminAlbum } from '../../../shared/platform'

export interface AlbumEditorTarget { id?: string; newEdition?: boolean; initialTitle?: string }
type Issue = 'loadFailed' | 'saveFailed' | 'conflict' | 'invalid' | 'positions' | 'forbidden'
type GroupType = AlbumGroup['release_type']
interface DraftFields {
  title: string
  groupTitle: string
  groupType: GroupType
  firstDate: string
  releaseDate: string
  territory: string
  label: string
  aliases: string
  groupAliases: string
  credits: AlbumCredit[]
  tracks: AlbumTrackPlacement[]
}

function fields(group?: AlbumGroup, edition?: AlbumEdition): DraftFields {
  return {
    title: edition?.title ?? '', groupTitle: group?.title ?? '', groupType: group?.release_type ?? 'album',
    firstDate: group?.first_date ?? '', releaseDate: edition?.release_date ?? '', territory: edition?.territory ?? '',
    label: edition?.details?.label ?? '', aliases: edition?.details?.aliases.join('\n') ?? '',
    groupAliases: group?.aliases?.join('\n') ?? '',
    credits: edition?.credits?.map(credit => ({ ...credit })) ?? [],
    tracks: edition?.tracks?.map(track => ({ ...track })) ?? [],
  }
}

const aliases = (text: string) => text.split('\n').map(v => v.trim()).filter(Boolean)
const optional = (text: string) => text.trim() || null
function errorCode(error: unknown) {
  if (typeof error === 'string') return error
  return typeof error === 'object' && error && 'code' in error ? error.code : undefined
}
const reference = (state?: AlbumState<AlbumGroup | AlbumEdition>) => state && { id: state.id, revision: state.revision }

export function useAlbumEditor(target: AlbumEditorTarget, saved: (state: AlbumState<AlbumEdition>) => void) {
  const form = reactive(fields())
  const group = ref<AlbumState<AlbumGroup>>()
  const edition = ref<AlbumState<AlbumEdition>>()
  const issue = ref<Issue>()
  const busy = ref(false)
  const ready = ref(false)
  const loading = ref(false)
  const selectedRecordingTitles = ref<Record<string, string>>({})
  const dirty = computed(() => JSON.stringify(form) !== JSON.stringify(fields(group.value?.entity, edition.value?.entity)))
  const disabled = computed(() => !ready.value || busy.value || issue.value === 'conflict' || issue.value === 'forbidden')
  let generation = 0
  let retry: { payload: string; key: string } | undefined
  onScopeDispose(() => { generation++ })

  function addArtist(id: string, title: string) {
    if (form.credits.length >= 50 || form.credits.some(credit => credit.artist_id === id)) return
    form.credits.push({ artist_id: id, credited_name: title, joinphrase: '' })
  }

  function addTrack(id: string, title: string) {
    if (form.tracks.length >= 500) return
    const last = form.tracks.at(-1)
    const disc = last?.disc || 1
    const position = Math.max(0, ...form.tracks.filter(track => track.disc === disc).map(track => track.position)) + 1
    form.tracks.push({ recording_id: id, disc, position })
    selectedRecordingTitles.value[id] = title
  }

  async function load() {
    const stamp = ++generation
    issue.value = undefined
    ready.value = false
    loading.value = !!target.id
    retry = undefined
    try {
      const source = target.id ? await readAdminAlbum('release', target.id) : undefined
      const family = source ? await readAdminAlbum('release_group', source.entity.group_id) : undefined
      if (stamp !== generation) return
      if (source?.archived || family?.archived) {
        issue.value = 'forbidden'
        return
      }
      group.value = family
      edition.value = target.newEdition ? undefined : source
      selectedRecordingTitles.value = source?.recording_titles ?? {}
      Object.assign(form, fields(family?.entity, target.newEdition ? undefined : source?.entity))
      if (!target.id && target.initialTitle) form.title = target.initialTitle
      if (target.newEdition && source) {
        form.title = family?.entity.title || source.entity.title
        form.credits = source.entity.credits?.map(credit => ({ ...credit })) || []
      }
      ready.value = true
    } catch (error) {
      if (stamp === generation) issue.value = errorCode(error) === 'AUTH_FORBIDDEN' ? 'forbidden' : 'loadFailed'
    } finally {
      if (stamp === generation) loading.value = false
    }
  }

  function draft(): AlbumDraft | undefined {
    const seen = new Set<string>()
    if (form.tracks.some(track => {
      const key = `${track.disc}:${track.position}`
      if (![track.disc, track.position].every(v => Number.isInteger(v) && v >= 1 && v <= 65535) || seen.has(key)) return true
      seen.add(key)
      return false
    })) {
      issue.value = 'positions'
      return
    }
    const groupEntity: AlbumGroup = {
      kind: 'release_group', title: form.groupTitle.trim() || form.title.trim(), release_type: form.groupType,
      first_date: optional(form.firstDate), aliases: aliases(form.groupAliases),
    }
    const groupChanged = !group.value || groupEntity.title !== group.value.entity.title
      || groupEntity.release_type !== group.value.entity.release_type || groupEntity.first_date !== (group.value.entity.first_date ?? null)
      || JSON.stringify(groupEntity.aliases) !== JSON.stringify(group.value.entity.aliases ?? [])
    const editionFields = fields(group.value?.entity, edition.value?.entity)
    if ((!edition.value && !form.credits.length) || form.credits.some(c => !c.credited_name.trim())) {
      issue.value = 'invalid'
      return
    }
    return {
      group: !target.newEdition && groupChanged ? groupEntity : null,
      current_group: reference(group.value), current_edition: reference(edition.value),
      edition: {
        title: form.title.trim(), release_date: optional(form.releaseDate), territory: optional(form.territory)?.toUpperCase() ?? null,
        details: { label: optional(form.label), aliases: aliases(form.aliases) },
        credits: !edition.value || JSON.stringify(editionFields.credits) !== JSON.stringify(form.credits) ? form.credits : null,
        tracks: !edition.value || JSON.stringify(editionFields.tracks) !== JSON.stringify(form.tracks) ? form.tracks : null,
      },
    }
  }

  async function save() {
    if (disabled.value || !form.title.trim()) return
    issue.value = undefined
    const body = draft()
    if (!body) return
    const payload = JSON.stringify(body)
    if (retry?.payload !== payload) retry = { payload, key: crypto.randomUUID() }
    const stamp = generation
    busy.value = true
    try {
      const result = await saveAdminAlbum(body, retry.key)
      if (stamp === generation) saved(result)
    } catch (error) {
      if (stamp !== generation) return
      const code = errorCode(error)
      issue.value = code === 'SYNC_CONFLICT' ? 'conflict' : code === 'VALIDATION_FAILED' ? 'invalid' : code === 'AUTH_FORBIDDEN' ? 'forbidden' : 'saveFailed'
    } finally {
      if (stamp === generation) busy.value = false
    }
  }

  return { form, group, edition, loading, busy, issue, disabled, ready, dirty, selectedRecordingTitles, addArtist, addTrack, load, save }
}
