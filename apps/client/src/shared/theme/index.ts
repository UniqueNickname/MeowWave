import { readPreference, writePreference } from '../preferences'

export type Theme = 'system' | 'light' | 'dark'
const storageKey = 'meowwave.theme'

export function getInitialTheme(): Theme {
  const saved = readPreference(storageKey)
  return saved === 'light' || saved === 'system' ? saved : 'dark'
}

export function applyTheme(theme: Theme): void {
  document.documentElement.dataset.theme = theme
  writePreference(storageKey, theme)
}
