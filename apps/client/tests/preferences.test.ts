import type { AppLocale } from '../src/shared/i18n'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { createApp, nextTick } from 'vue'
import App from '../src/app/App.vue'
import { createWorkspaceRouter } from '../src/pages/workspace/model/workspaceRouter'
import { createAppI18n, getInitialLocale } from '../src/shared/i18n'
import { getInitialTheme, themeOptions } from '../src/shared/theme'

const container = document.createElement('div')
let app: ReturnType<typeof createApp> | undefined

function open(locale: AppLocale) {
  app = createApp(App).use(createAppI18n(locale)).use(createWorkspaceRouter())
  app.mount(container)
}

async function select(id: string, value: string) {
  const control = container.querySelector<HTMLButtonElement>(id)!
  control.click()
  await nextTick()
  const popup = document.getElementById(control.getAttribute('aria-controls')!)
  const option = popup?.querySelector<HTMLElement>(`[role="option"][data-value="${value}"]`)
  expect(option).not.toBeNull()
  option!.click()
  await nextTick()
}

beforeEach(() => {
  localStorage.clear()
  document.documentElement.removeAttribute('data-theme')
  document.documentElement.lang = 'en'
  document.body.append(container)
})

afterEach(() => {
  app?.unmount()
  app = undefined
  container.remove()
})

describe('display preferences', () => {
  it('offers every edition and persists the selected theme', async () => {
    open('en')
    const trigger = container.querySelector<HTMLButtonElement>('#theme')!
    trigger.click()
    await nextTick()
    const options = [...document.querySelectorAll<HTMLElement>('[role="listbox"] [role="option"]')]
    expect(options.map(option => option.dataset.value)).toEqual(Object.keys(themeOptions))
    trigger.click()
    await nextTick()
    for (const value of Object.keys(themeOptions)) {
      await select('#theme', value)
      expect(document.documentElement.dataset.theme).toBe(value)
      expect(getInitialTheme()).toBe(value)
    }
    expect(Object.keys(themeOptions)).not.toContain('total-black')
    localStorage.setItem('meowwave.theme', 'obsolete')
    expect(getInitialTheme()).toBe('dark')
  })

  it.each(['persona-5-royal', 'persona-3-reload'])('falls back to Dark when the saved theme %s was removed', async (id) => {
    localStorage.setItem('meowwave.theme', id)
    expect(getInitialTheme()).toBe('dark')
    open('en')
    expect(document.documentElement.dataset.theme).toBe('dark')
    const trigger = container.querySelector<HTMLButtonElement>('#theme')!
    trigger.click()
    await nextTick()
    const options = [...document.querySelectorAll<HTMLElement>('[role="listbox"] [role="option"]')]
    expect(options.map(option => option.dataset.value)).not.toContain(id)
    expect(getInitialTheme()).toBe('dark')
  })

  it('restores Pop Print and its translated label', async () => {
    open('en')
    await select('#theme', 'popprint')
    expect(container.querySelector('#theme')?.textContent?.trim()).toBe('Pop Print')
    await select('#locale', 'ru')
    expect(container.querySelector('#theme')?.textContent?.trim()).toBe('Поп-принт')
    app?.unmount()

    open(getInitialLocale('en-US'))
    expect(document.documentElement.dataset.theme).toBe('popprint')
    expect(container.querySelector('#theme')?.textContent?.trim()).toBe('Поп-принт')
  })

  it('supports keyboard selection and Escape without changing the saved value', async () => {
    open('en')
    const trigger = container.querySelector<HTMLButtonElement>('#theme')!
    trigger.focus()
    const key = async (value: string) => {
      trigger.dispatchEvent(new KeyboardEvent('keydown', { key: value, bubbles: true, cancelable: true }))
      await nextTick()
    }
    await key('ArrowDown')
    expect(trigger.getAttribute('aria-expanded')).toBe('true')
    await key('Home')
    await key('Enter')
    expect(getInitialTheme()).toBe('system')
    expect(document.activeElement).toBe(trigger)
    await key('ArrowDown')
    await key('End')
    await key('Escape')
    expect(getInitialTheme()).toBe('system')
    expect(trigger.getAttribute('aria-expanded')).toBe('false')
    expect(document.querySelector('[role="listbox"]')).toBeNull()
  })

  it('uses the system locale when there is no supported saved locale', () => {
    localStorage.setItem('meowwave.locale', 'invalid')
    expect(getInitialLocale('ru-RU')).toBe('ru')
    expect(getInitialLocale('fr-FR')).toBe('en')
  })

  it('updates both document and UI and restores the saved selection', async () => {
    open('en')
    expect(container.querySelector('h1')?.textContent).toBe('MeowWave')
    await select('#locale', 'ru')
    await select('#theme', 'dark')
    expect(container.querySelector('h2')?.textContent).toBe('Оформление')
    expect(document.documentElement.lang).toBe('ru')
    expect(document.documentElement.dataset.theme).toBe('dark')
    app?.unmount()

    open(getInitialLocale('en-US'))
    expect(container.querySelector('h2')?.textContent).toBe('Оформление')
    expect(container.querySelector('#theme')?.textContent?.trim()).toBe('Тёмная')
    await select('#theme', 'system')
    expect(document.documentElement.dataset.theme).toBe('system')
  })
})
