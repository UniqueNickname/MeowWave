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

export function useArtistReleaseVisibility(scope: Ref<{ artistId: string; profile: string } | undefined>) {
  const hidden = ref<HiddenRelease[]>([])
  const aliases = ref<Record<string, string>>({})
  const ready = ref(false)
  const pending = ref<string>()
  const problem = ref(false)
  const status = ref<{ title: string; hidden: boolean }>()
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

  watch(scope, () => {
    ++version
    pending.value = undefined
    ready.value = false
    problem.value = false
    status.value = undefined
    hidden.value = []
    aliases.value = {}
    void load()
  }, { immediate: true })

  async function change(release: { id: string; title: string }, nextHidden: boolean) {
    const id = scope.value?.artistId
    if (!id || !ready.value || pending.value) return
    const stamp = version
    pending.value = release.id
    problem.value = false
    status.value = undefined
    try {
      const result = await invoke<Visibility>('artist_release_visibility', {
        artistId: id, change: { release_id: release.id, hidden: nextHidden },
      })
      if (stamp !== version) return
      accept(result)
      status.value = { title: release.title, hidden: nextHidden }
    } catch {
      if (stamp === version) problem.value = true
    } finally {
      if (stamp === version) pending.value = undefined
    }
  }

  return { hidden, aliases, ready, pending, problem, status, load, change }
}
