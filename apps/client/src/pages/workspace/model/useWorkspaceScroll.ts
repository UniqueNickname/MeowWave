import type { Ref } from 'vue'
import { nextTick, onMounted, onScopeDispose, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'

const MAX_ENTRIES = 100

export function useWorkspaceScroll(main: Ref<HTMLElement | undefined>) {
  const router = useRouter()
  const route = useRoute()
  const positions = new Map<string, number>()
  const key = () => JSON.stringify([router.options.history.state.position, route.fullPath])
  let previous = key()
  let popPending = false
  let historyNavigation = false
  let target: number | undefined
  let timer: ReturnType<typeof setTimeout> | undefined
  let observer: MutationObserver | undefined

  const unlisten = router.options.history.listen(() => { popPending = true })
  const unhook = router.afterEach((_to, _from, failure) => {
    if (failure) popPending = false
  })

  function cancel() {
    target = undefined
    clearTimeout(timer)
  }

  function apply() {
    const element = main.value
    if (!element || target === undefined) return
    element.scrollTop = target
    if (Math.abs(element.scrollTop - target) < 1) cancel()
  }

  watch(() => route.fullPath, () => {
    if (main.value) {
      positions.delete(previous)
      positions.set(previous, main.value.scrollTop)
      while (positions.size > MAX_ENTRIES) positions.delete(positions.keys().next().value!)
    }
    cancel()
    const next = key()
    historyNavigation = popPending
    popPending = false
    if (!historyNavigation) positions.delete(next)
    target = positions.get(next) ?? 0
    previous = next
    // Async cards and artwork can increase the scrollable height after the
    // first render. Retry until the position is reachable or the user acts.
    timer = setTimeout(cancel, 4000)
    void nextTick(apply)
  }, { flush: 'sync' })

  onMounted(() => {
    if (!main.value) return
    observer = new MutationObserver(apply)
    observer.observe(main.value, { childList: true, subtree: true, attributes: true, attributeFilter: ['src', 'class', 'style'] })
    main.value.addEventListener('load', apply, true)
    main.value.addEventListener('wheel', cancel, { passive: true })
    main.value.addEventListener('pointerdown', cancel)
    main.value.addEventListener('keydown', cancel)
  })
  onScopeDispose(() => {
    unlisten()
    unhook()
    cancel()
    observer?.disconnect()
    main.value?.removeEventListener('load', apply, true)
    main.value?.removeEventListener('wheel', cancel)
    main.value?.removeEventListener('pointerdown', cancel)
    main.value?.removeEventListener('keydown', cancel)
  })

  return { isHistoryNavigation: () => historyNavigation }
}
