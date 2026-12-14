import { expect, it, vi } from 'vitest'
import { createApp } from 'vue'
import UiFileUpload from '../src/shared/ui/UiFileUpload.vue'

it('emits native selection and dropped files', () => {
  const host = document.createElement('div')
  document.body.append(host)
  const pick = vi.fn()
  const files = vi.fn()
  const app = createApp(UiFileUpload, { title: 'Choose file', hint: 'Drop a playlist', formats: 'JSON', onPick: pick, onFiles: files })
  app.mount(host)
  try {
    host.querySelector('button')!.click()
    expect(pick).toHaveBeenCalledOnce()
    const file = new File(['{}'], 'mix.json')
    const event = new Event('drop', { bubbles: true, cancelable: true })
    Object.defineProperty(event, 'dataTransfer', { value: { files: [file] } })
    host.firstElementChild!.dispatchEvent(event)
    expect(event.defaultPrevented).toBe(true)
    expect(files).toHaveBeenCalledWith([file])
  }
  finally {
    app.unmount()
    host.remove()
  }
})
