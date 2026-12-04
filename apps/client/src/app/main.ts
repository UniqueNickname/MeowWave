import { createApp } from 'vue'
import { createAppI18n, getInitialLocale } from '../shared/i18n'
import '../shared/theme/tokens.css'
import App from './App.vue'

createApp(App)
  .use(createAppI18n(getInitialLocale(navigator.language)))
  .mount('#app')
