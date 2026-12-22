import type { UnlistenFn } from '@tauri-apps/api/event'
import type { Window as NativeWindow } from '@tauri-apps/api/window'
import type { InjectionKey } from 'vue'
import { isTauri } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { inject, onMounted, onUnmounted, provide, readonly, ref } from 'vue'

type WindowAction = 'minimize' | 'toggleMaximize' | 'close' | 'startDragging'

function createWindowChrome() {
  const available = ref(false)
  const maximized = ref(false)
  const busy = ref(false)
  let nativeWindow: NativeWindow | undefined
  let active = true
  let unlisten: UnlistenFn | undefined
  let revision = 0

  async function refresh() {
    const request = ++revision
    try {
      const value = await nativeWindow?.isMaximized()
      if (active && revision === request && value !== undefined) maximized.value = value
    } catch {
      // A subsequent native resize or user action can refresh this indicator.
    }
  }

  onMounted(async () => {
    if (!isTauri()) return
    try {
      const current = getCurrentWindow()
      // Other platforms retain their system decoration; browser previews have no
      // native window. Only an actual undecorated main window receives controls.
      if (await current.isDecorated() || !active) return
      nativeWindow = current
      available.value = true
      await refresh()
      const detach = await current.onResized(() => { void refresh() })
      if (!active) detach()
      else {
        unlisten = detach
        await refresh()
      }
    } catch {
      // A non-Windows build has no window-chrome permissions.
      // The controls are never shown against an unsupported runtime.
    }
  })

  onUnmounted(() => {
    active = false
    revision++
    unlisten?.()
  })

  async function run(action: WindowAction): Promise<void> {
    if (!nativeWindow || !available.value || busy.value) return
    if (action === 'startDragging') {
      // The OS owns the drag. Do not block a subsequent title-bar double click.
      await nativeWindow.startDragging()
      return
    }
    busy.value = true
    try {
      // close() follows Tauri's normal close-request path, not a forced destroy.
      await nativeWindow[action]()
      if (action === 'toggleMaximize') await refresh()
    } finally {
      busy.value = false
    }
  }

  return { available: readonly(available), maximized: readonly(maximized), busy: readonly(busy), run }
}

const windowChromeKey: InjectionKey<ReturnType<typeof createWindowChrome>> = Symbol('window-chrome')

export function provideWindowChrome() {
  const chrome = createWindowChrome()
  provide(windowChromeKey, chrome)
  return chrome
}

export function useWindowChrome() {
  return inject(windowChromeKey, createWindowChrome, true)
}
