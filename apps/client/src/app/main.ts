import { createApp } from 'vue'
import { createAppI18n, getInitialLocale } from '../shared/i18n'
import App from './App.vue'
import '@fontsource-variable/manrope'
import '@fontsource-variable/literata'
import '@fontsource-variable/roboto-condensed'
import '../shared/theme/tokens.css'
import '../shared/theme/editions.scss'

createApp(App)
  .use(createAppI18n(getInitialLocale(navigator.language)))
  .mount('#app')
