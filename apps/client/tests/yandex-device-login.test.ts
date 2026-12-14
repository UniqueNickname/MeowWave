import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { cancelYandexLogin, openYandexDevicePage, pollYandexLogin, startYandexLogin } from '../src/shared/platform'
import { deviceCodeSeconds, devicePollDelay } from '../src/widgets/import-panel/model/deviceLoginTiming'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: vi.fn(() => false) }))

describe('Yandex device authorization', () => {
  it('uses the native device authorization lifecycle without exposing the token', async () => {
    await startYandexLogin(true)
    expect(invoke).toHaveBeenLastCalledWith('yandex_music', { action: { kind: 'start', remember: true } })
    await pollYandexLogin()
    expect(invoke).toHaveBeenLastCalledWith('yandex_music', { action: { kind: 'poll' } })
    await openYandexDevicePage()
    expect(invoke).toHaveBeenLastCalledWith('yandex_music', { action: { kind: 'open_device_page' } })
    await cancelYandexLogin()
    expect(invoke).toHaveBeenLastCalledWith('yandex_music', { action: { kind: 'cancel_login' } })
  })

  it('rounds the countdown up and never extends an expired code', () => {
    expect(deviceCodeSeconds(6000, 1000)).toBe(5)
    expect(deviceCodeSeconds(6000, 5999)).toBe(1)
    expect(deviceCodeSeconds(6000, 7000)).toBe(0)
  })

  it('honors provider polling intervals, including slow-down responses', () => {
    expect(devicePollDelay(5)).toBe(5000)
    expect(devicePollDelay(10)).toBe(10000)
    expect(devicePollDelay(0)).toBe(1000)
    expect(devicePollDelay(Number.NaN)).toBe(5000)
  })
})
