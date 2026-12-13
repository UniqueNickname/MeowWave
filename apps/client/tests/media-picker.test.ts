import { expect, it, onTestFinished, vi } from 'vitest'
import { createApp, h, nextTick, ref } from 'vue'
import { UiMediaPicker } from '../src/shared/ui'

it('renders artwork cards, requires a selection, and disables changes during submission', async () => {
  const selected = ref('')
  const busy = ref(false)
  const error = ref<string>()
  const submit = vi.fn()
  const cancel = vi.fn()
  const root = document.createElement('div')
  const cover = 'data:image/webp;base64,fixture'
  const app = createApp({
    render: () => h(UiMediaPicker, {
      modelValue: selected.value,
      'onUpdate:modelValue': (value: string) => { selected.value = value },
      title: 'Choose a playlist',
      items: [
        { id: 'first', title: 'Desk Mix', subtitle: 'Tracks 12', artwork: cover },
        { id: 'second', title: 'Night Mix' },
      ],
      submitLabel: 'Add',
      cancelLabel: 'Cancel',
      emptyLabel: 'No playlists',
      busy: busy.value,
      error: error.value,
      onSubmit: submit,
      onCancel: cancel,
    }),
  })
  app.mount(root)
  onTestFinished(() => app.unmount())
  const cards = () => Array.from(root.querySelectorAll<HTMLButtonElement>('button[aria-pressed]'))
  const confirm = () => root.querySelector<HTMLButtonElement>('button[type="submit"]')!
  const form = root.querySelector('form')!
  expect(cards()).toHaveLength(2)
  expect(cards()[0]?.querySelector('img')?.getAttribute('src')).toBe(cover)
  expect(cards()[1]?.querySelector('svg')).not.toBeNull()
  expect(confirm().disabled).toBe(true)
  form.dispatchEvent(new Event('submit', { cancelable: true }))
  expect(submit).not.toHaveBeenCalled()

  cards()[1]!.click()
  await nextTick()
  expect(selected.value).toBe('second')
  expect(cards().map(card => card.getAttribute('aria-pressed'))).toEqual(['false', 'true'])
  expect(confirm().disabled).toBe(false)
  form.dispatchEvent(new Event('submit', { cancelable: true }))
  expect(submit).toHaveBeenCalledOnce()

  busy.value = true
  await nextTick()
  expect(cards().every(card => card.disabled)).toBe(true)
  expect(confirm().disabled).toBe(true)
  busy.value = false
  error.value = 'Try again'
  await nextTick()
  expect(root.querySelector('[role="alert"]')?.textContent).toBe('Try again')
  expect(cards()[1]?.getAttribute('aria-pressed')).toBe('true')
  expect(confirm().disabled).toBe(false)
  Array.from(root.querySelectorAll('button')).find(button => button.textContent?.trim() === 'Cancel')!.click()
  expect(cancel).toHaveBeenCalledOnce()
})
