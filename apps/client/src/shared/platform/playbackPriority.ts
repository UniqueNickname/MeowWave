// Explicit playback gets priority over the next speculative/import request.
let active = 0
let idle = Promise.resolve()
let wake: (() => void) | undefined

export function beginForegroundPlayback() {
  if (active++ === 0) idle = new Promise<void>(resolve => { wake = resolve })
  let released = false
  return () => {
    if (released) return
    released = true
    if (--active === 0) {
      wake?.()
      wake = undefined
    }
  }
}

export async function waitForForegroundPlayback(current: () => boolean) {
  while (current()) {
    if (!active) return true
    await idle
  }
  return false
}
