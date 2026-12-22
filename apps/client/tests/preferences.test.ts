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
  it('uses localized track count inflections for library playlist subtitles', () => {
    const ru = createAppI18n('ru').global
    const en = createAppI18n('en').global
    expect(ru.t('libraryPlaylistSubtitle', 1)).toBe('Плейлист · 1 трек')
    expect(ru.t('libraryPlaylistSubtitle', 22)).toBe('Плейлист · 22 трека')
    expect(ru.t('libraryPlaylistSubtitle', 76)).toBe('Плейлист · 76 треков')
    expect(en.t('libraryPlaylistSubtitle', 1)).toBe('Playlist · 1 track')
    expect(en.t('libraryPlaylistSubtitle', 76)).toBe('Playlist · 76 tracks')
  })

  it('retains the theme mechanism but hides the selector for a single edition', async () => {
    open('en')
    await nextTick()
    expect(Object.keys(themeOptions)).toEqual(['dark'])
    expect(container.querySelector('#theme')).toBeNull()
    expect(document.documentElement.dataset.theme).toBe('dark')
    expect(localStorage.getItem('meowwave.theme')).toBe('dark')
  })

  it.each(['system', 'light', 'crimson-tide', 'lacquer', 'eclipse', 'manga', 'vinyl', 'redline', 'popprint', 'persona-5-royal', 'persona-3-reload', 'obsolete'])('migrates saved %s to Dark', async (id) => {
    localStorage.setItem('meowwave.theme', id)
    expect(getInitialTheme()).toBe('dark')
    open('en')
    await nextTick()
    expect(document.documentElement.dataset.theme).toBe('dark')
    expect(localStorage.getItem('meowwave.theme')).toBe('dark')
    expect(container.querySelector('#theme')).toBeNull()
  })

  it('supports keyboard language selection and Escape without changing the saved value', async () => {
    open('en')
    const trigger = container.querySelector<HTMLButtonElement>('#locale')!
    trigger.focus()
    const key = async (value: string) => {
      trigger.dispatchEvent(new KeyboardEvent('keydown', { key: value, bubbles: true, cancelable: true }))
      await nextTick()
    }
    await key('ArrowDown')
    expect(trigger.getAttribute('aria-expanded')).toBe('true')
    await key('End')
    await key('Enter')
    expect(document.documentElement.lang).toBe('ru')
    expect(document.activeElement).toBe(trigger)
    await key('ArrowDown')
    await key('Home')
    await key('Escape')
    expect(document.documentElement.lang).toBe('ru')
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
    expect(container.querySelector('h2')?.textContent).toBe('Оформление')
    expect(document.documentElement.lang).toBe('ru')
    expect(document.documentElement.dataset.theme).toBe('dark')
    app?.unmount()

    open(getInitialLocale('en-US'))
    expect(container.querySelector('h2')?.textContent).toBe('Оформление')
    expect(container.querySelector('#theme')).toBeNull()
    expect(document.documentElement.dataset.theme).toBe('dark')
  })
})
