import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { enter, getRouter, mount, signIn } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(),
  isTauri: () => true,
  Channel: class { onmessage = vi.fn() },
}))

const original = {
  enabled: true, auto_cleanup_enabled: true, max_managed_bytes: 5368709120, reserve_free_bytes: 268435456,
  used_bytes: 1250000000, storage_directory: 'C:/Default/managed-audio', storage_root: null as string | null,
  profile_directory: 'C:/Default/profile', device_id: '00000000-0000-4000-8000-000000000001', storage_directory_available: true,
  directory_migration_pending: false, directory_migration_target: null as string | null,
  directory_move_error: null as string | null, legacy_audio_only: false,
}
function mockPolicy(initial = original) {
  let policy = { ...initial }
  const fallback = vi.mocked(invoke).getMockImplementation()!
  const save = vi.fn(async (value: typeof original) => {
    policy = { ...policy, ...value }
    return value
  })
  const move = vi.fn(async (root: string | null) => {
    policy.directory_migration_pending = true
    policy.directory_migration_target = `${root ?? 'C:/Default'}/profile`
    return { ...policy }
  })
  const cancel = vi.fn(async () => {
    policy.directory_migration_pending = false
    policy.directory_migration_target = null
    policy.directory_move_error = null
    return { ...policy }
  })
  const restart = vi.fn(async () => undefined)
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'auto_download_policy') return { ...policy }
    if (command === 'set_auto_download_policy') return save((args as { policy: typeof original }).policy)
    if (command === 'set_download_directory') return move((args as { root: string | null }).root)
    if (command === 'cancel_directory_migration') return cancel()
    if (command === 'restart_for_directory_migration') return restart()
    if (command === 'lyrics_library_status') return { total: 1, found: 1, pending: 0, missing: 0 }
    return fallback(command, args)
  })
  return { save, move, cancel, restart, read: () => policy, update: (value: Partial<typeof original>) => { policy = { ...policy, ...value } } }
}
async function openGeneral() {
  await signIn()
  mount.querySelector<HTMLButtonElement>('#open-settings')!.click()
  await vi.waitFor(() => expect(mount.querySelector('#open-general-settings')).not.toBeNull())
  mount.querySelector<HTMLButtonElement>('#open-general-settings')!.click()
  await vi.waitFor(() => expect(mount.querySelector('#auto-download-enabled')).not.toBeNull())
}
function click(id: string) {
  mount.querySelector<HTMLButtonElement>(id)!.click()
}
function control(id: string) {
  return mount.querySelector<HTMLInputElement>(id)!
}
function checkSaved() {
  expect(mount.querySelector('#save-auto-download')).toBeNull()
}

describe('local download settings', () => {
  it('autosaves only valid policy after edits and preserves exact untouched byte limits; general no longer polls lyrics', async () => {
    const { save, move } = mockPolicy()
    await openGeneral()
    checkSaved()
    expect(mount.textContent).toContain('1.25 of 5.37 GB')
    expect(mount.querySelector('#lyrics-library-heading')).toBeNull()
    expect(vi.mocked(invoke).mock.calls.some(([command]) => command === 'lyrics_library_status')).toBe(false)
    enter('#auto-download-root', 'D:/Music')
    click('#auto-download-enabled')
    await vi.waitFor(() => expect(save).toHaveBeenCalledWith({ enabled: false, auto_cleanup_enabled: true, max_managed_bytes: 5368709120, reserve_free_bytes: 268435456 }))
    expect(invoke).toHaveBeenCalledWith('set_auto_download_policy', { policy: expect.anything(), expectedProfileDirectory: original.profile_directory, expectedDeviceId: original.device_id })
    expect(control('#auto-download-root').value).toBe('D:/Music')
    expect(move).not.toHaveBeenCalled()
    enter('#auto-download-budget', '1')
    enter('#auto-download-budget', '10')
    await vi.waitFor(() => expect(save).toHaveBeenCalledTimes(2))
    expect(save).toHaveBeenLastCalledWith({ enabled: false, auto_cleanup_enabled: true, max_managed_bytes: 10000000000, reserve_free_bytes: 268435456 })
    checkSaved()
  })

  it('serializes an in-flight save without overwriting subsequent edits, and flushes before navigation', async () => {
    const { save, read, update } = mockPolicy()
    let complete!: () => void
    save.mockImplementationOnce(async value => {
      await new Promise<void>(resolve => { complete = resolve })
      update(value)
      return value
    })
    await openGeneral()
    click('#auto-cleanup-enabled')
    await vi.waitFor(() => expect(save).toHaveBeenCalledTimes(1))
    enter('#auto-download-budget', '12')
    enter('#auto-download-reserve', '300')
    expect(control('#auto-download-budget').value).toBe('12')
    expect(save).toHaveBeenCalledTimes(1)
    complete()
    await getRouter().push('/settings')
    expect(read()).toMatchObject({ auto_cleanup_enabled: false, max_managed_bytes: 12000000000, reserve_free_bytes: 300000000 })
    expect(save).toHaveBeenCalledTimes(2)
    click('#open-general-settings')
    await vi.waitFor(() => expect(control('#auto-download-budget')?.value).toBe('12'))
    expect(mount.querySelector('#auto-cleanup-enabled')?.getAttribute('aria-checked')).toBe('false')
  })

  it('keeps stale in-flight and debounced writes scoped to the original profile', async () => {
    const { save, update } = mockPolicy()
    let complete!: () => void
    save.mockImplementationOnce(async (value) => {
      await new Promise<void>(resolve => { complete = resolve })
      return value
    })
    await openGeneral()
    click('#auto-cleanup-enabled')
    await vi.waitFor(() => expect(save).toHaveBeenCalledTimes(1))
    update({ profile_directory: 'E:/Other/profile', storage_root: 'E:/Other', max_managed_bytes: 20000000000 })
    // Poll observes a different local profile despite the settings route staying mounted.
    await vi.waitFor(() => expect(control('#auto-download-budget')?.value).toBe('20'), { timeout: 6500 })
    expect(control('#auto-download-root').value).toBe('E:/Other')
    complete()
    await vi.waitFor(() => expect(mount.querySelector('#auto-download-policy-status')?.textContent).toContain('automatically'))
    expect(control('#auto-download-budget').value).toBe('20')
    expect(save).toHaveBeenCalledTimes(1)
    click('#auto-download-enabled')
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('set_auto_download_policy', { policy: expect.anything(), expectedProfileDirectory: 'E:/Other/profile', expectedDeviceId: original.device_id }))
  }, 10000)

  it('discards an old device response when the same profile directory is re-paired', async () => {
    const { save, update } = mockPolicy()
    let complete!: () => void
    save.mockImplementationOnce(async (value) => {
      await new Promise<void>(resolve => { complete = resolve })
      return value
    })
    await openGeneral()
    click('#auto-cleanup-enabled')
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('set_auto_download_policy', { policy: expect.anything(), expectedProfileDirectory: original.profile_directory, expectedDeviceId: original.device_id }))
    const newDevice = '00000000-0000-4000-8000-000000000002'
    update({ device_id: newDevice, max_managed_bytes: 30000000000 })
    await vi.waitFor(() => expect(control('#auto-download-budget')?.value).toBe('30'), { timeout: 6500 })
    complete()
    await vi.waitFor(() => expect(mount.querySelector('#auto-download-policy-status')?.textContent).toContain('automatically'))
    expect(control('#auto-download-budget').value).toBe('30')
    expect(mount.querySelector('#auto-cleanup-enabled')?.getAttribute('aria-checked')).toBe('true')
    expect(save).toHaveBeenCalledTimes(1)
    click('#auto-download-enabled')
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('set_auto_download_policy', { policy: expect.anything(), expectedProfileDirectory: original.profile_directory, expectedDeviceId: newDevice }))
  }, 10000)

  it('does not save invalid input or loop on errors, and allows explicit retry', async () => {
    const { save } = mockPolicy()
    save.mockRejectedValueOnce('OFFLINE')
    await openGeneral()
    enter('#auto-download-budget', '')
    await vi.waitFor(() => expect(mount.querySelector('#auto-download-policy-status')?.textContent).toContain('valid'))
    expect(save).not.toHaveBeenCalled()
    enter('#auto-download-budget', '9')
    await vi.waitFor(() => expect(mount.querySelector('#retry-auto-download-policy')).not.toBeNull())
    expect(control('#auto-download-budget').value).toBe('9')
    expect(save).toHaveBeenCalledTimes(1)
    await getRouter().push('/settings')
    expect(getRouter().currentRoute.value.name).toBe('general-settings')
    click('#retry-auto-download-policy')
    await vi.waitFor(() => expect(save).toHaveBeenCalledTimes(2))
    await vi.waitFor(() => expect(mount.querySelector('#retry-auto-download-policy')).toBeNull())
  })

  it('shows unavailable directory and does not affect autosave', async () => {
    mockPolicy({ ...original, storage_directory_available: false })
    await openGeneral()
    expect(mount.querySelector('[aria-labelledby="auto-download-heading"] [role="alert"]')?.textContent).toContain('Could not create the folder')
    expect(mount.querySelector('#auto-download-enabled')).not.toBeNull()
  })

  it('shows real progress and blocks navigation until the copy is verified', async () => {
    const { move, restart, cancel, update, read } = mockPolicy()
    let finish!: () => void
    move.mockImplementationOnce(async (root) => {
      await new Promise<void>(resolve => { finish = resolve })
      update({ directory_migration_pending: true, directory_migration_target: `${root}/profile` })
      return read()
    })
    await openGeneral()
    enter('#auto-download-root', 'D:/Music')
    await vi.waitFor(() => expect(mount.querySelector('#change-download-directory')).not.toBeNull())
    click('#change-download-directory')
    await vi.waitFor(() => expect(move).toHaveBeenCalledOnce())
    const dialog = () => mount.querySelector('dialog[data-modal-blocking="true"]')
    await vi.waitFor(() => expect(dialog()).not.toBeNull())
    expect(dialog()?.textContent).toContain('Preparing the profile')
    expect(mount.querySelector('#restart-directory-migration')).toBeNull()
    const command = vi.mocked(invoke).mock.calls.find(([name]) => name === 'set_download_directory')
    const progress = (command?.[1] as { progress: { onmessage: (event: unknown) => void } }).progress
    progress.onmessage({ phase: 'copying', files_done: 1, files_total: 4, bytes_done: 500000000, bytes_total: 2000000000 })
    await vi.waitFor(() => expect(dialog()?.textContent).toContain('25%'))
    expect(dialog()?.textContent).toContain('Files: 1 of 4')
    await getRouter().push('/settings')
    expect(getRouter().currentRoute.value.name).toBe('general-settings')
    expect(restart).not.toHaveBeenCalled()
    progress.onmessage({ phase: 'copying', files_done: 4, files_total: 4, bytes_done: 2000000000, bytes_total: 2000000000 })
    progress.onmessage({ phase: 'verifying', files_done: 0, files_total: 0, bytes_done: 0, bytes_total: 0 })
    await vi.waitFor(() => expect(dialog()?.textContent).toContain('Verifying copied files'))
    expect(mount.querySelector('#restart-directory-migration')).toBeNull()
    finish()
    await vi.waitFor(() => expect(mount.querySelector('#restart-directory-migration')).not.toBeNull())
    expect(dialog()?.textContent).toContain('100%')
    expect(dialog()?.textContent).toContain('Files: 4 of 4')
    click('#cancel-directory-migration')
    await vi.waitFor(() => expect(cancel).toHaveBeenCalledOnce())
    await vi.waitFor(() => expect(dialog()).toBeNull())
  })

  it('stages profile relocation and explicitly restarts or cancels without claiming the move completed', async () => {
    const { move, restart, cancel } = mockPolicy()
    await openGeneral()
    expect(mount.textContent).toContain('C:/Default/profile')
    enter('#auto-download-root', 'D:/Music')
    expect(move).not.toHaveBeenCalled()
    await vi.waitFor(() => expect(mount.querySelector('#change-download-directory')).not.toBeNull())
    click('#change-download-directory')
    await vi.waitFor(() => expect(mount.querySelector('#restart-directory-migration')).not.toBeNull())
    expect(move).toHaveBeenCalledWith('D:/Music')
    expect(mount.textContent).toContain('C:/Default/profile')
    expect(mount.textContent).toContain('D:/Music/profile')
    expect(mount.textContent).not.toContain('Move complete')
    expect(restart).not.toHaveBeenCalled()
    click('#cancel-directory-migration')
    await vi.waitFor(() => expect(mount.querySelector('#restart-directory-migration')).toBeNull())
    expect(cancel).toHaveBeenCalledOnce()
    enter('#auto-download-root', 'E:/Media')
    await vi.waitFor(() => expect(mount.querySelector('#change-download-directory')).not.toBeNull())
    click('#change-download-directory')
    await vi.waitFor(() => expect(mount.querySelector('#restart-directory-migration')).not.toBeNull())
    click('#restart-directory-migration')
    await vi.waitFor(() => expect(restart).toHaveBeenCalledOnce())
  })

  it('keeps the existing directory on request failure and restores a previously staged request', async () => {
    const { move, restart } = mockPolicy({ ...original, directory_migration_pending: true, directory_migration_target: 'E:/Media/profile' })
    await openGeneral()
    expect(mount.textContent).toContain('E:/Media/profile')
    expect(control('#auto-download-root').disabled).toBe(true)
    expect(restart).not.toHaveBeenCalled()
    click('#cancel-directory-migration')
    await vi.waitFor(() => expect(control('#auto-download-root').disabled).toBe(false))
    move.mockRejectedValueOnce('DOWNLOAD_DIRECTORY_NOT_EMPTY')
    enter('#auto-download-root', 'D:/Music')
    await vi.waitFor(() => expect(mount.querySelector('#change-download-directory')).not.toBeNull())
    click('#change-download-directory')
    await vi.waitFor(() => expect(mount.querySelector('#directory-migration-error')?.textContent).toContain('different files'))
    expect(mount.textContent).toContain('C:/Default/profile')
    expect(mount.querySelector('#restart-directory-migration')).toBeNull()
    expect(control('#auto-download-root').value).toBe('D:/Music')
  })

  it('permits same-root legacy upgrade and preserves old root after startup error', async () => {
    const { move } = mockPolicy({ ...original, storage_root: 'D:/Music', legacy_audio_only: true, directory_move_error: 'DIRECTORY_MIGRATION_FAILED' })
    await openGeneral()
    expect(mount.textContent).toContain('C:/Default/profile')
    expect(mount.querySelector('#directory-migration-error')).not.toBeNull()
    expect(control('#auto-download-root').value).toBe('D:/Music')
    click('#cancel-directory-migration')
    await vi.waitFor(() => expect(mount.querySelector('#directory-migration-error')).toBeNull())
    await vi.waitFor(() => expect(mount.querySelector('#change-download-directory')).not.toBeNull())
    click('#change-download-directory')
    await vi.waitFor(() => expect(move).toHaveBeenCalledWith('D:/Music'))
  })
})
