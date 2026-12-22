import type { AppLocale, Messages } from '../i18n'
import type { useWindowChrome } from '../platform'
import { useI18n } from 'vue-i18n'
import { notify } from './notifications'

// Explicit dispatch avoids dependence on Tauri's injected attribute event handler.
// Only the directly hit, marked surface can drag; interactive descendants never do.
export function useWindowDragRegion(chrome: ReturnType<typeof useWindowChrome>) {
  const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })

  return async (event: MouseEvent) => {
    if (!chrome.available.value || event.button !== 0 || event.buttons !== 1
      || !(event.target instanceof Element) || !event.target.hasAttribute('data-window-drag-region')) return
    event.preventDefault()
    try {
      await chrome.run(event.detail === 2 ? 'toggleMaximize' : 'startDragging')
    } catch {
      notify.error(t('windowActionFailed'))
    }
  }
}
