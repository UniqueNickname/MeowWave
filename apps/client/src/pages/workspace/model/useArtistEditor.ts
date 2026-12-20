import type { ArtistArchivePlan, ArtistCandidate, ArtistState } from '../../../shared/platform'
import { computed, onScopeDispose, reactive, ref } from 'vue'
import { archiveAdminArtist, previewArtistArchive, previewArtistName, readAdminArtist, saveAdminArtist, validateArtistArchive } from '../../../shared/platform'

const lineBreak = /\r?\n/

interface ArtistForm { name: string; display: string; aliases: string; biography: string; language: string; country: string }
function fields(artist?: ArtistState['entity']): ArtistForm {
  return {
    name: artist?.name ?? '',
    display: artist?.display_name ?? '',
    aliases: artist?.aliases?.join('\n') ?? '',
    biography: artist?.biography ?? '',
    language: artist?.language ?? '',
    country: artist?.country ?? '',
  }
}

type Issue = 'loadFailed' | 'previewFailed' | 'saveFailed' | 'conflict' | 'invalid' | 'archiveFailed'

function code(error: unknown) {
  if (typeof error === 'string') return error
  if (error && typeof error === 'object' && 'code' in error) return error.code
  return undefined
}

export function useArtistEditor(onSave: (state: ArtistState) => void) {
  const form = reactive(fields())
  const original = ref<ArtistState>()
  const target = ref<string>()
  const loading = ref(false)
  const working = ref(false)
  const issue = ref<Issue>()
  const preview = ref<{ name: string; items: ArtistCandidate[]; truncated: boolean }>()
  const plan = ref<ArtistArchivePlan>()
  const confirmed = ref(false)
  const loadReady = ref(false)
  const archived = computed(() => original.value?.archived ?? false)
  const candidates = computed(() => preview.value?.name === form.name.trim() ? preview.value.items : [])
  const truncated = computed(() => preview.value?.name === form.name.trim() && preview.value.truncated)
  const dirty = computed(() => JSON.stringify(form) !== JSON.stringify(fields(original.value?.entity)))
  const disabled = computed(() => loading.value || working.value || archived.value || !loadReady.value || !!plan.value)
  let generation = 0
  let retry: { payload: string; key: string } | undefined
  let pendingArchive: { id: string; key: string } | undefined
  onScopeDispose(() => { generation++ })

  async function load(id?: string, initialName?: string) {
    const stamp = ++generation
    target.value = id
    issue.value = undefined
    original.value = undefined
    preview.value = undefined
    confirmed.value = false
    plan.value = undefined
    retry = undefined
    pendingArchive = undefined
    working.value = false
    loadReady.value = !id
    loading.value = !!id
    Object.assign(form, fields())
    if (!id) {
      form.name = initialName ?? ''
      return
    }
    try {
      const value = await readAdminArtist(id)
      if (stamp !== generation) return
      if (!value || value.id !== id || value.entity.kind !== 'artist') throw new Error('Unexpected artist')
      original.value = value
      Object.assign(form, fields(value.entity))
      loadReady.value = true
    } catch {
      if (stamp === generation) issue.value = 'loadFailed'
    } finally {
      if (stamp === generation) loading.value = false
    }
  }

  async function check() {
    const name = form.name.trim()
    if (!name || disabled.value) return
    working.value = true
    issue.value = undefined
    const stamp = generation
    try {
      await lookup(name, stamp)
    } catch {
      if (stamp === generation) issue.value = 'previewFailed'
    } finally {
      if (stamp === generation) working.value = false
    }
  }

  async function lookup(name: string, stamp: number) {
    const result = await previewArtistName(name, target.value)
    if (stamp !== generation) return
    preview.value = { name, ...result }
    confirmed.value = false
  }

  function resetPreview() {
    preview.value = undefined
    confirmed.value = false
  }

  async function save() {
    const name = form.name.trim()
    if (!name || disabled.value || issue.value === 'conflict') return
    const stamp = generation
    working.value = true
    issue.value = undefined
    const needsPreview = name !== original.value?.entity.name
    try {
      if (needsPreview && preview.value?.name !== name) {
        try {
          await lookup(name, stamp)
        } catch {
          if (stamp === generation) issue.value = 'previewFailed'
          return
        }
      }
      if (stamp !== generation || (needsPreview && (candidates.value.length || truncated.value) && !confirmed.value)) return
      const artist = {
        name, display_name: form.display.trim() || null, biography: form.biography.trim() || null,
        language: form.language.trim() || null, country: form.country.trim().toUpperCase() || null,
        aliases: form.aliases.split(lineBreak).map(value => value.trim()).filter(Boolean),
      }
      if (artist.aliases.length > 50 || artist.aliases.some(alias => alias.length > 300)) {
        issue.value = 'invalid'
        return
      }
      const payload = JSON.stringify([artist, original.value?.revision])
      if (retry?.payload !== payload) retry = { payload, key: crypto.randomUUID() }
      const value = await saveAdminArtist(artist, retry.key, original.value)
      if (stamp === generation) onSave(value)
    } catch (error) {
      if (stamp === generation) issue.value = code(error) === 'SYNC_CONFLICT' ? 'conflict' : code(error) === 'VALIDATION_FAILED' ? 'invalid' : 'saveFailed'
    } finally {
      if (stamp === generation) working.value = false
    }
  }

  async function prepareArchive() {
    if (!original.value || working.value || archived.value || dirty.value) return
    const stamp = generation
    issue.value = undefined
    working.value = true
    try {
      const result = await previewArtistArchive(original.value)
      if (stamp === generation) {
        plan.value = result
        pendingArchive = undefined
      }
    } catch (error) {
      if (stamp === generation) issue.value = code(error) === 'SYNC_CONFLICT' ? 'conflict' : 'archiveFailed'
    } finally {
      if (stamp === generation) working.value = false
    }
  }

  async function archive() {
    if (!plan.value || working.value) return
    const id = plan.value.plan_id
    const stamp = generation
    issue.value = undefined
    working.value = true
    try {
      if (pendingArchive?.id !== id) {
        await validateArtistArchive(id)
        pendingArchive = { id, key: crypto.randomUUID() }
      }
      if (stamp !== generation) return
      const result = await archiveAdminArtist(id, pendingArchive.key)
      if (stamp === generation) onSave(result)
    } catch (error) {
      if (stamp === generation) {
        if (code(error) === 'SYNC_CONFLICT') {
          plan.value = undefined
          issue.value = 'conflict'
        } else issue.value = 'archiveFailed'
      }
    } finally {
      if (stamp === generation) working.value = false
    }
  }

  return { form, original, loading, working, issue, plan, candidates, truncated, confirmed, archived, dirty, disabled, load, check, resetPreview, save, prepareArchive, archive }
}
