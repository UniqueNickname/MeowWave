import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { enter, mount, signIn, submit } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

const portrait = 'https://cdn-images.dzcdn.net/images/artist/red/500x500.jpg'
const thumbnail = 'data:image/jpeg;base64,/9j/'
const artist = { id: '123', name: 'Example Band', artwork: portrait, release_count: 19 }

it.each([thumbnail, null])('settles the native image for a seeded artist route (result %s)', async (image) => {
  const fallback = vi.mocked(invoke).getMockImplementation()!
  let release!: () => void
  const pending = new Promise<string | null>((resolve) => { release = () => resolve(image) })
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'catalog_discovery') {
      const { request } = args as { request: { scope?: string } }
      return { artists: request.scope === 'artist' ? [] : [artist], albums: [], tracks: [], next_offset: null, partial: false }
    }
    if (command === 'discovery_artwork' && (args as { url: string }).url === portrait) return pending
    return fallback(command, args)
  })
  await signIn()
  enter('#catalog-query', 'Example')
  submit('#catalog-search')
  const card = () => mount.querySelector<HTMLButtonElement>('#catalog-discovery button:has([title="Example Band"])')
  await vi.waitFor(() => expect(card()).not.toBeNull())
  card()!.click()
  const header = () => mount.querySelector('#workspace-heading')?.closest('header')
  await vi.waitFor(() => expect(header()?.textContent).toContain(artist.name))
  expect(header()?.querySelector('img')).toBeNull()
  release()
  await vi.waitFor(() => expect(header()?.querySelector('img')?.getAttribute('src')).toBe(image ?? portrait))
  expect(vi.mocked(invoke).mock.calls.filter(([command, args]) =>
    command === 'discovery_artwork' && (args as { url?: string })?.url === portrait)).toHaveLength(1)
  const element = header()!.querySelector('img')!
  Object.defineProperties(element, {
    complete: { value: true }, naturalWidth: { value: 500 }, naturalHeight: { value: 500 },
  })
  const canvas = vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({
    drawImage: vi.fn(),
    getImageData: () => {
      if (!image) throw new DOMException('tainted', 'SecurityError')
      return { data: new Uint8ClampedArray([210, 25, 75, 255, 210, 25, 75, 255]) }
    },
  } as unknown as CanvasRenderingContext2D)
  try {
    element.dispatchEvent(new Event('load'))
    expect(canvas).not.toHaveBeenCalled()
    expect(header()?.style.getPropertyValue('--artist-banner-rgb')).toBe('')
    expect(header()?.querySelectorAll('img')).toHaveLength(1)
    expect(element.getAttribute('src')).toBe(image ?? portrait)
  } finally {
    canvas.mockRestore()
  }
})
