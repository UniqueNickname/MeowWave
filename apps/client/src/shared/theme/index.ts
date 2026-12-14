import { readPreference, writePreference } from '../preferences'

export const themeOptions = {
  system: 'system',
  light: 'light',
  dark: 'dark',
  'crimson-tide': 'themeCrimsonTide',
  'lacquer': 'themeLacquer',
  'eclipse': 'themeEclipse',
  'manga': 'themeManga',
  'vinyl': 'themeVinyl',
  'redline': 'themeRedline',
  'popprint': 'themePopprint',
  'persona-5-royal': 'themePersona5Royal',
  'persona-3-reload': 'themePersona3Reload',
  'total-black': 'themeTotalBlack',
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
