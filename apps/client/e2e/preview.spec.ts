import { expect, test } from '@playwright/test'
import runtimeFixture from '../tests/support/native-runtime.json' with { type: 'json' }

test('browser preview switches language with keyboard and restores language and theme after reload', async ({ page }) => {
  await page.goto('/')
  await expect(page.getByRole('heading', { name: 'Appearance' })).toBeVisible()
  await expect(page.getByText('Browser preview', { exact: true })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Sign in' })).toHaveCount(0)

  const language = page.getByRole('combobox', { name: 'Language' })
  await language.focus()
  await language.press('Enter')
  await expect(page.getByRole('listbox')).toBeVisible()
  await language.press('ArrowDown')
  await language.press('Enter')
  await expect(page.locator('html')).toHaveAttribute('lang', 'ru')
  await expect(page.getByRole('heading', { name: 'Оформление' })).toBeVisible()

  await page.locator('#theme').click()
  await page.getByRole('option', { name: 'Светлая', exact: true }).click()
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'light')
  await page.reload()
  await expect(page.locator('html')).toHaveAttribute('lang', 'ru')
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'light')
})

test('limited native adapter can open settings but never requests download controls', async ({ page }) => {
  const unexpected: string[] = []
  await page.exposeFunction('unexpectedCommand', (name: string) => unexpected.push(name))
  await page.addInitScript((runtime) => {
    Reflect.set(window, 'isTauri', true)
    Reflect.set(window, '__TAURI_INTERNALS__', {
      async invoke(name: string) {
        if (name === 'auth_profile') return null
        if (name === 'native_runtime') return runtime
        await Reflect.get(window, 'unexpectedCommand')(name)
        throw new Error(`Unexpected command ${name}`)
      },
    })
  }, runtimeFixture)
  await page.goto('/#/settings/general')
  await expect(page.getByRole('heading', { name: 'General settings' })).toBeVisible()
  await expect(page.getByText('fixture-arm64', { exact: true })).toBeVisible()
  await expect(page.getByRole('heading', { name: 'Browser preview' })).toHaveCount(0)
  expect(unexpected).toEqual([])
})
