import { expect, test } from '@playwright/test'

for (const variant of [
  { width: 1360, locale: 'ru', pending: 'Копирование завершено и файлы проверены', restart: 'Перезапустить', lyrics: 'Тексты песен' },
  { width: 530, locale: 'en', pending: 'Copying and verification are complete', restart: 'Restart', lyrics: 'Song lyrics' },
]) {
  test(`general profile preferences ${variant.locale}`, async ({ page }, info) => {
    await page.setViewportSize({ width: variant.width, height: 900 })
    await page.addInitScript(({ locale }) => {
      localStorage.setItem('meowwave.locale', locale)
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, 'policyWrites', 0)
      Reflect.set(window, 'folderWrites', 0)
      Reflect.set(window, 'restartCalls', 0)
      const policy = { enabled: true, auto_cleanup_enabled: true, max_managed_bytes: 5368709120, reserve_free_bytes: 268435456 }
      let pending = false
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: { policy?: typeof policy, progress?: { onmessage: (progress: unknown) => void } }) {
          if (name === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
          if (name === 'auth_profile') return { id: 'fixture-user', username: 'Listener', role: 'user', status: 'active', version: 1 }
          const state = () => ({ ...policy, used_bytes: 1250000000, profile_directory: 'C:/Default/profile', storage_directory: 'C:/Default/profile/managed-audio', storage_root: null, storage_directory_available: true, directory_migration_pending: pending, directory_migration_target: pending ? 'D:/Music/profile' : null })
          if (name === 'auto_download_policy') return state()
          if (name === 'set_auto_download_policy') {
            Reflect.set(window, 'policyWrites', Reflect.get(window, 'policyWrites') + 1)
            Object.assign(policy, args?.policy)
            return policy
          }
          if (name === 'set_download_directory') {
            Reflect.set(window, 'folderWrites', Reflect.get(window, 'folderWrites') + 1)
            args?.progress?.onmessage({ phase: 'copying', files_done: 1, files_total: 4, bytes_done: 500000000, bytes_total: 2000000000 })
            await new Promise<void>((resolve) => {
              Reflect.set(window, 'finishCopy', resolve)
            })
            args?.progress?.onmessage({ phase: 'copying', files_done: 4, files_total: 4, bytes_done: 2000000000, bytes_total: 2000000000 })
            args?.progress?.onmessage({ phase: 'verifying', files_done: 0, files_total: 0, bytes_done: 0, bytes_total: 0 })
            pending = true
            return state()
          }
          if (name === 'cancel_directory_migration') { pending = false; return state() }
          if (name === 'restart_for_directory_migration') Reflect.set(window, 'restartCalls', Reflect.get(window, 'restartCalls') + 1)
          if (name === 'lyrics_library_status') return { total: 1, found: 1, pending: 0, missing: 0 }
          if (name === 'followed_artists' || name === 'download_queue') return []
          if (name === 'playlist_page' || name === 'catalog_page' || name === 'recommendations' || name === 'recommendation_cached') return { items: [], next_cursor: null }
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (name === 'download_inventory_snapshot') return { revision: 'fixture', preview_total: 0, items: [] }
          if (name === 'audio_control') return { generation: 1, title: null, state: 'idle', position_ms: 0, can_seek: false, volume: 0.5 }
          return null
        },
        transformCallback() { return 0 },
      })
    }, variant)
    await page.goto('/')
    await page.locator('#open-settings').click()
    await page.locator('#open-general-settings').click()
    const panel = page.locator('[aria-labelledby="auto-download-heading"]')
    await expect(panel).toBeVisible()
    await expect(page.getByRole('heading', { name: variant.lyrics, exact: true })).toHaveCount(0)
    await panel.locator('#auto-download-root').fill('D:/Music')
    await panel.locator('#auto-download-enabled').click()
    await expect.poll(() => page.evaluate(() => Reflect.get(window, 'policyWrites'))).toBe(1)
    await expect(panel.locator('#auto-download-root')).toHaveValue('D:/Music')
    expect(await page.evaluate(() => Reflect.get(window, 'folderWrites'))).toBe(0)
    await expect(panel.locator('#save-auto-download')).toHaveCount(0)
    await panel.locator('#auto-download-policy-status').scrollIntoViewIfNeeded()
    await page.screenshot({ path: info.outputPath('profile-autosave.png') })
    await panel.locator('#change-download-directory').click()
    const dialog = page.locator('dialog[data-modal-blocking="true"]')
    await expect(dialog).toBeVisible()
    await expect(dialog.getByText('25%')).toBeVisible()
    await expect(dialog.locator('#profile-move-progress')).toHaveAttribute('value', '25')
    await expect(dialog.locator('#restart-directory-migration')).toHaveCount(0)
    await page.keyboard.press('Escape')
    await expect(dialog).toBeVisible()
    await page.screenshot({ path: info.outputPath('profile-copying.png') })
    expect(await page.evaluate(() => Reflect.get(window, 'restartCalls'))).toBe(0)
    await page.evaluate(() => Reflect.get(window, 'finishCopy')())
    await expect(dialog.getByText(variant.pending, { exact: false })).toBeVisible()
    await expect(dialog.getByText('100%')).toBeVisible()
    await expect(panel.getByText('C:/Default/profile', { exact: true })).toBeVisible()
    await expect(dialog.getByText('D:/Music/profile', { exact: true })).toBeVisible()
    await page.screenshot({ path: info.outputPath('profile-ready-restart.png') })
    expect(await page.evaluate(() => Reflect.get(window, 'restartCalls'))).toBe(0)
    await dialog.getByRole('button', { name: variant.restart, exact: true }).click()
    await expect.poll(() => page.evaluate(() => Reflect.get(window, 'restartCalls'))).toBe(1)
    await expect(dialog).toBeVisible()
  })
}
