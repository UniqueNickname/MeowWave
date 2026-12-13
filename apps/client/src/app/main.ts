import { createApp } from 'vue'
import { createWorkspaceRouter } from '../pages/workspace'
import { createAppI18n, getInitialLocale } from '../shared/i18n'
import App from './App.vue'
import '@fontsource-variable/manrope'
import '@fontsource-variable/literata'
import '@fontsource-variable/roboto-condensed'
import '../shared/theme/tokens.css'
import '../shared/theme/editions.scss'
import '../shared/styles/scrollbars.scss'

const router = createWorkspaceRouter()
const app = createApp(App)
  .use(createAppI18n(getInitialLocale(navigator.language)))
  .use(router)
void router.isReady().then(() => app.mount('#app'))
