import type { Ref } from 'vue'
import { ref, watch } from 'vue'
import { invoke } from '../../../shared/platform'

interface HiddenRelease {
  release_id: string
  title: string
  release_type?: string | null
  release_date?: string | null
}
interface Visibility {
  hidden_releases: HiddenRelease[]
  release_visibility_ids: Record<string, string>
}

export interface ArtistVisibilityScope { artistId: string; profile: string }

export function useArtistReleaseVisibility(scope: Ref<ArtistVisibilityScope | undefined>) {
  const hidden = ref<HiddenRelease[]>([])
  const aliases = ref<Record<string, string>>({})
  const ready = ref(false)
  const pending = ref<string>()
  const problem = ref(false)
  let version = 0
  function accept(result: Visibility) {
    if (!Array.isArray(result?.hidden_releases)
      || result.hidden_releases.some(item => typeof item.release_id !== 'string' || typeof item.title !== 'string')) {
      throw new Error('INVALID_RELEASE_VISIBILITY')
    }
    hidden.value = result.hidden_releases
    aliases.value = result.release_visibility_ids ?? {}
    ready.value = true
  }

  async function load() {
    const id = scope.value?.artistId
    if (!id || pending.value) return
    const stamp = ++version
    problem.value = false
    try {
      const result = await invoke<Visibility>('artist_release_visibility', { artistId: id })
      if (stamp === version) accept(result)
    } catch {
      if (stamp === version) problem.value = true
    }
  }

  watch([() => scope.value?.artistId, () => scope.value?.profile], () => {
    ++version
    pending.value = undefined
    ready.value = false
    problem.value = false
    hidden.value = []
    aliases.value = {}
    void load()
  }, { immediate: true })

  interface ExactRelease { id: string }
  async function change(release: ExactRelease, nextHidden: boolean) {
    const id = scope.value?.artistId
    if (!id || !ready.value || pending.value) return false
    const stamp = version
    pending.value = release.id
    problem.value = false
    try {
      const result = await invoke<Visibility>('artist_release_visibility', {
        artistId: id, change: { release_id: release.id, hidden: nextHidden },
      })
      if (stamp !== version) return false
      accept(result)
      return true
    } catch {
      if (stamp === version) problem.value = true
      return false
    } finally {
      if (stamp === version) pending.value = undefined
    }
  }

  function canPrefer(a: string, b: string) {
    return Boolean(scope.value && ready.value && aliases.value[a] && aliases.value[b] && aliases.value[a] !== aliases.value[b])
  }

  function hiddenId(id: string) {
    return hidden.value.find(item => (aliases.value[item.release_id] ?? item.release_id) === aliases.value[id])?.release_id
  }

  async function prefer(selected: ExactRelease, other: ExactRelease) {
    const started = scope.value
    if (!canPrefer(selected.id, other.id) || pending.value) return false
    const restore = hiddenId(selected.id)
    // Restore first so a partial network failure never hides both versions.
    if (restore && !await change({ ...selected, id: restore }, false)) return false
    if (scope.value?.artistId !== started?.artistId || scope.value?.profile !== started?.profile
      || !canPrefer(selected.id, other.id) || hiddenId(selected.id)) return false
    return Boolean(hiddenId(other.id)) || await change(other, true)
  }

  return { hidden, aliases, ready, pending, problem, load, change, prefer, canPrefer }
}

export type ArtistReleaseVisibility = ReturnType<typeof useArtistReleaseVisibility>
