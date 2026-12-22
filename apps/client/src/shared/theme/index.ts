import { readPreference, writePreference } from '../preferences'

export const themeOptions = {
  dark: 'dark',
} as const

export type Theme = keyof typeof themeOptions
const storageKey = 'meowwave.theme'

export function getInitialTheme(): Theme {
  const saved = readPreference(storageKey)
  return saved && Object.hasOwn(themeOptions, saved) ? saved as Theme : 'dark'
}

export function applyTheme(theme: Theme): void {
  document.documentElement.dataset.theme = theme
  writePreference(storageKey, theme)
}
