import type {AppLocale} from '../src/shared/i18n';
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { createApp, nextTick } from 'vue'
import App from '../src/app/App.vue'
import {  createAppI18n, getInitialLocale } from '../src/shared/i18n'

import { getInitialTheme, themeOptions } from '../src/shared/theme'

const container = document.createElement('div')
let app: ReturnType<typeof createApp> | undefined

function open(locale: AppLocale) {
  app = createApp(App).use(createAppI18n(locale))
  app.mount(container)
}

async function select(id: string, value: string) {
  const control = container.querySelector<HTMLSelectElement>(id)!
  control.value = value
  control.dispatchEvent(new Event('change', { bubbles: true }))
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
    const options = [...container.querySelectorAll<HTMLOptionElement>('#theme option')]
    expect(options.map((option) => option.value)).toEqual(Object.keys(themeOptions))
    for (const value of Object.keys(themeOptions)) {
      await select('#theme', value)
      expect(document.documentElement.dataset.theme).toBe(value)
      expect(getInitialTheme()).toBe(value)
    }
    localStorage.setItem('meowwave.theme', 'obsolete')
    expect(getInitialTheme()).toBe('dark')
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
    expect(container.querySelector<HTMLSelectElement>('#theme')?.value).toBe('dark')
    await select('#theme', 'system')
    expect(document.documentElement.dataset.theme).toBe('system')
  })
})
