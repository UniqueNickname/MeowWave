import type { CatalogTrack } from '../src/shared/platform'
import { invoke } from '@tauri-apps/api/core'
import { beforeEach, expect, it, vi } from 'vitest'
import { effectScope, ref } from 'vue'
import { useTrackLikes } from '../src/entities/playback-queue'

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

it('resolves a multi-disc album offline in bounded batches, shares canonical state and reuses the warm cache', async () => {
  const scope = effectScope()
  try {
    const likes = scope.run(() => useTrackLikes(() => 0))!
    const ids = Array.from({ length: 220 }, (_, index) => String(1000 + index))
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      expect(command).toBe('discovery_track_states')
      const { discoveryIds } = args as { discoveryIds: string[] }
      return Object.fromEntries(discoveryIds.map(id => [id, id === '1000' || id === '1100'
        ? { kind: 'known', recording: { ...track, like: active } }
        : { kind: 'missing' }]))
    })
    likes.loadDiscovery(ids)
    likes.loadDiscovery(ids.slice(50))
    expect(likes.discoveryLike('1000')).toBeUndefined()
    await vi.waitFor(() => expect(likes.discoveryState('1219')).toEqual({ kind: 'missing' }))
    expect(vi.mocked(invoke).mock.calls.map(([, args]) => (args as { discoveryIds: string[] }).discoveryIds.length)).toEqual([100, 100, 20])
    expect(likes.read(track)).toEqual(active)
    expect(likes.discoveryLike('1000')).toEqual(active)
    likes.changed(track, { ...inactive, pending: true })
    expect(likes.discoveryLike('1100')).toEqual({ ...inactive, pending: true })
    likes.loadDiscovery(ids)
    await Promise.resolve()
    expect(invoke).toHaveBeenCalledTimes(3)
  } finally {
    scope.stop()
  }
})

it('retries a failed local read and discards an in-flight alias from another profile', async () => {
  const scope = effectScope()
  try {
    const profile = ref('first')
    const likes = scope.run(() => useTrackLikes(() => 0, () => profile.value))!
    const batch = { 123: { kind: 'known', recording: { ...track, like: active } } }
    vi.mocked(invoke).mockRejectedValueOnce('SYNC_STORAGE_UNAVAILABLE').mockResolvedValueOnce(batch)
    likes.loadDiscovery(['123'])
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledTimes(1))
    expect(likes.discoveryState('123')).toBeUndefined()
    likes.loadDiscovery(['123'])
    await vi.waitFor(() => expect(likes.discoveryLike('123')).toEqual(active))

    let resolve!: (value: unknown) => void
    vi.mocked(invoke).mockImplementationOnce(() => new Promise(done => { resolve = done }))
    likes.loadDiscovery(['124'])
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledTimes(3))
    profile.value = 'second'
    vi.mocked(invoke).mockResolvedValueOnce({ 124: { kind: 'ambiguous' } })
    likes.loadDiscovery(['124'])
    resolve({ 124: batch[123] })
    await vi.waitFor(() => expect(likes.discoveryState('124')).toEqual({ kind: 'ambiguous' }))
    expect(likes.discoveryLike('123')).toBeUndefined()
    expect(likes.discoveryLike('124')).toBeUndefined()
    expect(likes.read({ ...track, like: active })).toBeUndefined()
  } finally {
    scope.stop()
  }
})

it('keeps the last confirmed heart during revalidation and follows a canonical rebind', async () => {
  const scope = effectScope()
  try {
    const revision = ref(0)
    const likes = scope.run(() => useTrackLikes(() => revision.value))!
    vi.mocked(invoke).mockResolvedValueOnce({ 123: { kind: 'known', recording: { ...track, like: active } } })
    likes.loadDiscovery(['123'])
    await vi.waitFor(() => expect(likes.discoveryLike('123')).toEqual(active))
    revision.value++
    expect(likes.discoveryLike('123')).toEqual(active)
    expect(likes.discoveryFresh('123')).toBe(false)

    const canonical = { ...track, id: 'new-canonical', like: inactive }
    vi.mocked(invoke).mockResolvedValueOnce({ 123: { kind: 'known', recording: canonical } })
    likes.loadDiscovery(['123'])
    await vi.waitFor(() => expect(likes.discoveryState('123')).toEqual({ kind: 'known', recording: canonical }))
    expect(likes.discoveryFresh('123')).toBe(true)
    expect(likes.discoveryLike('123')).toEqual(inactive)
    likes.changed(canonical, active)
    expect(likes.discoveryLike('123')).toEqual(active)
  } finally {
    scope.stop()
  }
})
