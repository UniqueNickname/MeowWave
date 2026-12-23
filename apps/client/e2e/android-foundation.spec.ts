import { expect, test } from '@playwright/test'

for (const fixture of [
  { width: 390, height: 844, locale: 'ru', ready: 'Нативный клиент запущен.' },
  { width: 320, height: 640, locale: 'en', ready: 'Native client started.' },
]) {
  test(`Android foundation checks real bridge contract without desktop commands (${fixture.locale})`, async ({ page }, info) => {
    await page.setViewportSize({ width: fixture.width, height: fixture.height })
    await page.addInitScript(({ locale }) => {
      localStorage.setItem('meowwave.locale', locale)
      Reflect.set(window, 'androidCalls', [])
      Reflect.set(window, 'androidNativeFail', true)
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string) {
          Reflect.get(window, 'androidCalls').push(name)
          if (name !== 'native_runtime' || Reflect.get(window, 'androidNativeFail')) throw new Error('unavailable')
          return {
            platform: 'android',
            architecture: 'aarch64',
            version: '0.1.0',
            capabilities: { playback: false, secure_credentials: false, downloads: false },
          }
        },
      })
    }, fixture)
    await page.goto('/')
    await expect(page.getByRole('alert')).toBeVisible()
    await page.screenshot({ path: info.outputPath('android-foundation-error.png') })
    await page.evaluate(() => Reflect.set(window, 'androidNativeFail', false))
    // Retry is the only actionable control; account and playback are not yet shipped.
    await page.getByRole('button').click()
    await expect(page.getByRole('status')).toContainText(fixture.ready)
    await expect(page.getByText('aarch64', { exact: true })).toBeVisible()
    await expect(page.getByRole('button')).toHaveCount(0)
    await expect(page.getByRole('textbox')).toHaveCount(0)
    expect(await page.evaluate(() => Reflect.get(window, 'androidCalls'))).toEqual(['native_runtime', 'native_runtime'])
    await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
    await page.screenshot({ path: info.outputPath('android-foundation-ready.png') })
  })
}
