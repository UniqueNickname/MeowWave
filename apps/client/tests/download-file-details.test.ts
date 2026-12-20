import type { DownloadItem } from '../src/shared/platform'
import { expect, it, vi } from 'vitest'
import { createApp, defineComponent, h, nextTick, ref } from 'vue'
import { DownloadFileDetails } from '../src/features/manage-downloads'
import { createAppI18n } from '../src/shared/i18n'

it('shows provenance for this file, then updates on replacement and rejects a signed URL', async () => {
  const item = ref<DownloadItem>({
    recording_id: 'one', title: 'Recording', size_bytes: 100, duration_ms: 1000,
    file_details: {
      delivery: 'storage',
      origin: {
        provider: 'youtube', method: 'provider_download', confidence: 'verified_descriptor',
        source_url: 'https://www.youtube.com/watch?v=dQw4w9WgXcQ',
      },
      audio: { container: 'flac', codec: 'flac', bitrate: 711000, sample_rate: 44100 },
    },
  })
  const root = document.createElement('div')
  document.body.append(root)
  const copy = vi.fn().mockResolvedValue(undefined)
  const previous = Object.getOwnPropertyDescriptor(navigator, 'clipboard')
  Object.defineProperty(navigator, 'clipboard', { value: { writeText: copy }, configurable: true })
  const app = createApp(defineComponent(() => () => h(DownloadFileDetails, { item: item.value })))
  app.use(createAppI18n('en')).mount(root)
  try {
    root.querySelector('summary')!.click()
    expect(root.querySelector('details')?.open).toBe(true)
    expect(root.textContent).toContain('YouTube')
    expect(root.textContent).toContain('Shared Storage')
    expect(root.textContent).toContain('FLAC')
    expect(root.textContent).toContain('711 kbps')
    expect(root.textContent).toContain('44.1 kHz')
    root.querySelector<HTMLButtonElement>('[aria-label="Copy source address"]')!.click()
    expect(copy).toHaveBeenCalledWith('https://www.youtube.com/watch?v=dQw4w9WgXcQ')
    item.value = { ...item.value, file_details: {
      delivery: 'manual',
      origin: {
        provider: 'youtube', method: 'manual_edit', confidence: 'verified_descriptor',
        source_url: 'https://www.youtube.com/watch?v=dQw4w9WgXcQ&sig=private',
      },
      audio: null,
    } }
    await nextTick()
    expect(root.textContent).toContain('Manual edit')
    expect(root.textContent).not.toContain('FLAC')
    expect(root.querySelector('input')).toBeNull()
    item.value = { ...item.value, file_details: { delivery: 'local_import', origin: null, audio: null } }
    await nextTick()
    expect(root.textContent).toContain('Local import')
    expect(root.textContent).toContain('Local file')
    expect(root.textContent).not.toContain('Unknown')
    expect(root.textContent).not.toContain('YouTube')
    expect(root.querySelector('input')).toBeNull()
    item.value = { ...item.value, file_details: {
      delivery: 'local_import', declared_import_origin: 'Monochrome', origin: null, audio: null,
    } }
    await nextTick()
    expect(root.textContent).toContain('Monochrome')
    expect(root.textContent).toContain('Entered manually')
    expect(root.textContent).toContain('Local import')
    expect(root.textContent).not.toContain('Local file')
    expect(root.querySelector('input')).toBeNull()
    item.value = { ...item.value, file_details: {
      delivery: 'storage', local_file: true, declared_import_origin: 'Monochrome', origin: null, audio: null,
    } }
    await nextTick()
    expect(root.textContent).toContain('Shared Storage')
    expect(root.textContent).toContain('Monochrome')
    expect(root.textContent).toContain('Entered manually')
    expect(root.querySelector('input')).toBeNull()
    item.value = { ...item.value, file_details: {
      delivery: 'storage', local_file: true, origin: null, audio: null,
    } }
    await nextTick()
    expect(root.textContent).toContain('Local file')
    expect(root.textContent).not.toContain('Monochrome')
    item.value = { ...item.value, file_details: { delivery: null, origin: null, legacy_provider: 'soundcloud', audio: null } }
    await nextTick()
    expect(root.textContent).toContain('SoundCloud')
    expect(root.querySelector('input')).toBeNull()
    item.value = { ...item.value, file_details: null }
    await nextTick()
    expect(root.textContent).not.toContain('Local import')
    expect(root.textContent).toContain('Unknown')
    expect(root.textContent).toContain('No measured audio characteristics are available.')
  } finally {
    if (previous) Object.defineProperty(navigator, 'clipboard', previous)
    else Reflect.deleteProperty(navigator, 'clipboard')
    app.unmount()
    root.remove()
  }
})
