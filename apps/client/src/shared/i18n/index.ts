import { createI18n } from 'vue-i18n'
import { readPreference, writePreference } from '../preferences'
import en from './locales/en/common.json'
import ru from './locales/ru/common.json'

export type AppLocale = 'en' | 'ru'
export type Messages = typeof en
const storageKey = 'meowwave.locale'

export function getInitialLocale(systemLanguage: string): AppLocale {
  const saved = readPreference(storageKey)
  if (saved === 'en' || saved === 'ru') return saved
  return systemLanguage.toLowerCase().split('-')[0] === 'ru' ? 'ru' : 'en'
}

export function createAppI18n(locale: AppLocale) {
  return createI18n<[Messages], AppLocale>({
    legacy: false,
    locale,
    fallbackLocale: 'en',
    messages: { en, ru },
  })
}

export function applyLocale(locale: AppLocale): void {
  document.documentElement.lang = locale
  writePreference(storageKey, locale)
}
