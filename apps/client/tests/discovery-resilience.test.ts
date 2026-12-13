import type { DiscoveryRequest, DiscoveryResult } from '../src/shared/platform'
import { invoke } from '@tauri-apps/api/core'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { effectScope, nextTick, ref } from 'vue'
import { useCatalogDiscovery } from '../src/features/discover-music'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

const result: DiscoveryResult = {
  artists: [{ id: '123', name: 'Artist', artwork: null }],
  albums: [],
  tracks: [],
  partial: false,
  next_offset: null,
}

afterEach(() => {
  vi.useRealTimers()
  vi.resetAllMocks()
})

describe('discovery resilience', () => {
  it('keeps the previous artist visible on refresh failure and retries after reconnect', async () => {
    const scope = effectScope()
    const request = ref<DiscoveryRequest>({ scope: 'artist', id: '123' })
    const revision = ref(0)
    vi.mocked(invoke).mockResolvedValueOnce(result).mockRejectedValueOnce('SERVICE_UNAVAILABLE').mockResolvedValueOnce(result)
    const discovery = scope.run(() => useCatalogDiscovery(() => request.value, () => revision.value))!
    try {
      await vi.waitFor(() => expect(discovery.result.value).toEqual(result))
      revision.value++
      expect(discovery.result.value).toEqual(result)
      await vi.waitFor(() => expect(discovery.failed.value).toBe(true))
      expect(discovery.result.value).toEqual(result)
      window.dispatchEvent(new Event('online'))
      await vi.waitFor(() => expect(discovery.failed.value).toBe(false))
      expect(vi.mocked(invoke)).toHaveBeenCalledTimes(3)
      expect(discovery.result.value).toEqual(result)
    } finally {
      scope.stop()
    }
  })

  it('recovers while the OS remains online and stops retrying after leaving the page', async () => {
    vi.useFakeTimers()
    const scope = effectScope()
    const request = ref<DiscoveryRequest | undefined>({ scope: 'artist', id: '123' })
    vi.mocked(invoke).mockRejectedValue('SERVER_UNREACHABLE')
    const discovery = scope.run(() => useCatalogDiscovery(() => request.value, () => 0))!
    try {
      await vi.advanceTimersByTimeAsync(0)
      expect(discovery.failed.value).toBe(true)
      await vi.advanceTimersByTimeAsync(29999)
      expect(invoke).toHaveBeenCalledTimes(1)
      await vi.advanceTimersByTimeAsync(1)
      expect(invoke).toHaveBeenCalledTimes(2)
      request.value = undefined
      await vi.advanceTimersByTimeAsync(300000)
      expect(invoke).toHaveBeenCalledTimes(2)
    } finally {
      scope.stop()
    }
  })

  it('does not show an old artist on a new request or apply its late response', async () => {
    const scope = effectScope()
    const request = ref<DiscoveryRequest>({ scope: 'artist', id: '123' })
    let finish!: (value: DiscoveryResult) => void
    vi.mocked(invoke).mockImplementationOnce(() => new Promise<DiscoveryResult>((resolve) => { finish = resolve }))
      .mockResolvedValueOnce({ ...result, artists: [{ id: '456', name: 'Other', artwork: null }] })
    const discovery = scope.run(() => useCatalogDiscovery(() => request.value, () => 0))!
    try {
      request.value = { scope: 'artist', id: '456' }
      await vi.waitFor(() => expect(discovery.result.value?.artists[0]?.id).toBe('456'))
      finish(result)
      await nextTick()
      expect(discovery.result.value?.artists[0]?.id).toBe('456')
    } finally {
      scope.stop()
    }
  })
})
