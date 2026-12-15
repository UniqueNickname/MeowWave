import type { CatalogTrack } from '../src/shared/platform'
import { invoke } from '@tauri-apps/api/core'
import { beforeEach, expect, it, vi } from 'vitest'
import { effectScope, ref } from 'vue'
import { useTrackLikes } from '../src/pages/workspace/model/useTrackLikes'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

const track: CatalogTrack = { id: 'song', title: 'Song', artists: [], version_kind: 'unknown' }
const inactive = { active: false, pending: false, conflict: false }
const active = { ...inactive, active: true }
beforeEach(() => {
  vi.mocked(invoke).mockReset()
})

it('hydrates a snapshot without likes and refreshes the same recording for all views after sync', async () => {
  const scope = effectScope()
  try {
    const revision = ref(0)
    const likes = scope.run(() => useTrackLikes(() => revision.value))!
    vi.mocked(invoke).mockResolvedValue({ song: { ...track, like: active } })
    expect(likes.read(track)).toBeUndefined()
    await vi.waitFor(() => expect(likes.read(track)).toEqual(active))
    expect(likes.read({ ...track, like: inactive })).toEqual(active)
    expect(invoke).toHaveBeenCalledTimes(1)
    vi.mocked(invoke).mockResolvedValue({ song: { ...track, like: inactive } })
    revision.value++
    likes.read(track)
    await vi.waitFor(() => expect(likes.read(track)).toEqual(inactive))
    expect(likes.read({ ...track, like: active })).toEqual(inactive)
  } finally {
    scope.stop()
  }
})

it('does not overwrite a local like operation with an older in-flight projection or page', async () => {
  const scope = effectScope()
  try {
    const likes = scope.run(() => useTrackLikes(() => 0))!
    let complete!: (result: Record<string, CatalogTrack>) => void
    vi.mocked(invoke).mockImplementation(() => new Promise(resolve => { complete = resolve }))
    likes.read({ ...track, like: inactive })
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledTimes(1))
    likes.changed(track, active)
    complete({ song: { ...track, like: inactive } })
    await Promise.resolve()
    await Promise.resolve()
    likes.remember(track, inactive)
    expect(likes.read(track)).toEqual(active)
  } finally {
    scope.stop()
  }
})
