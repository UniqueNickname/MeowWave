import { createApp } from 'vue'
import { AndroidFoundationPage } from '../pages/android-foundation'
import { applyLocale, createAppI18n, getInitialLocale } from '../shared/i18n'
import '@fontsource-variable/manrope'
import '../shared/theme/tokens.css'
import '../shared/theme/editions.scss'
import '../shared/styles/scrollbars.scss'

// The Android shell begins without importing or mounting desktop routes.
document.documentElement.dataset.ambientMobile = ''
const locale = getInitialLocale(navigator.language)
applyLocale(locale)
createApp(AndroidFoundationPage).use(createAppI18n(locale)).mount('#app')
