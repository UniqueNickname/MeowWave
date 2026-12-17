import type { ArtworkColor } from '../src/shared/artwork-color'
import { afterEach, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, ref } from 'vue'
import { createArtworkColorCache, dominantColor, sampleLoadedArtwork } from '../src/shared/artwork-color'
import { UiCollectionHeader } from '../src/shared/ui'

function pixels(...rows: readonly (readonly [count: number, red: number, green: number, blue: number, alpha: number])[]) {
  const values: number[] = []
  for (const [count, red, green, blue, alpha] of rows) {
    for (let i = 0; i < count; i++) values.push(red, green, blue, alpha)
  }
  return new Uint8ClampedArray(values)
}

afterEach(() => { vi.restoreAllMocks() })

it('selects a representative chromatic accent without chasing noise or transparency', () => {
  const red: ArtworkColor = [212, 40, 89]
  const accent = pixels([80, 240, 240, 240, 255], [20, ...red, 255], [40, 0, 200, 0, 0])
  expect(dominantColor(accent)).toEqual(red)
  expect(dominantColor(accent)).toEqual(red)
  expect(dominantColor(pixels([98, 30, 30, 30, 255], [2, 255, 0, 0, 255]))).toEqual([30, 30, 30])
  expect(dominantColor(pixels([100, 255, 255, 255, 255]))).toEqual([255, 255, 255])
  expect(dominantColor(pixels([100, 0, 0, 0, 255]))).toEqual([0, 0, 0])
  expect(dominantColor(pixels([100, 130, 128, 131, 255]))).toEqual([130, 128, 131])
  expect(dominantColor(pixels([100, 255, 0, 0, 12]))).toBeNull()
})

it('deduplicates and bounds cached analysis; the artwork version invalidates the result', async () => {
  const read = createArtworkColorCache()
  const sample = vi.fn((): ArtworkColor => [10, 20, 30])
  const first = read('art?v=1', sample)
  expect(read('art?v=1', sample)).toBe(first)
  const second = read('art?v=2', sample)
  expect(await read('art?v=3', sample)).toBeNull()
  await Promise.all([first, second])
  expect(await read('art?v=1', sample)).toEqual([10, 20, 30])
  expect(sample).toHaveBeenCalledTimes(2)
  for (let i = 0; i < 32; i++) await read(`other${i}`, sample)
  await read('art?v=1', sample)
  expect(sample).toHaveBeenCalledTimes(35)
})

function dimensions(image: HTMLImageElement, width = 1600, height = 800) {
  Object.defineProperties(image, {
    complete: { value: true }, naturalWidth: { value: width }, naturalHeight: { value: height },
  })
}

it('samples the loaded element within a 64px edge; retains fallback for tainted or oversized sources', () => {
  const drawImage = vi.fn()
  const getImageData = vi.fn(() => ({ data: pixels([10, 255, 0, 0, 255]) }))
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({ drawImage, getImageData } as unknown as CanvasRenderingContext2D)
  const image = document.createElement('img')
  dimensions(image)
  expect(sampleLoadedArtwork(image)).toEqual([255, 0, 0])
  expect(drawImage).toHaveBeenCalledWith(image, 0, 0, 64, 32)
  getImageData.mockImplementationOnce(() => { throw new DOMException('tainted', 'SecurityError') })
  expect(sampleLoadedArtwork(image)).toBeNull()
  const oversized = document.createElement('img')
  dimensions(oversized, 10_000, 10_000)
  expect(sampleLoadedArtwork(oversized)).toBeNull()
  expect(drawImage).toHaveBeenCalledTimes(2)
})

it('tints only the opt-in artist header and clears stale colors on navigation', async () => {
  const root = document.createElement('div')
  const artwork = ref('data:image/png;base64,YXJ0aXN0')
  const artist = ref(true)
  const canvas = { drawImage: vi.fn(), getImageData: vi.fn(() => ({ data: pixels([12, 232, 42, 90, 255]) })) }
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(canvas as unknown as CanvasRenderingContext2D)
  const app = createApp({ setup: () => () => h(UiCollectionHeader, {
    featured: true, artwork: artwork.value, banner: artist.value, tintFromArtwork: artist.value,
  }, () => h('h1', 'Collection')) })
  app.mount(root)
  try {
    const rgb = () => root.querySelector('header')!.style.getPropertyValue('--artist-banner-rgb')
    const simulateLoad = () => {
      const img = root.querySelector<HTMLImageElement>('img')!
      dimensions(img)
      img.dispatchEvent(new Event('load'))
    }
    expect(rgb()).toBe('')
    simulateLoad()
    await vi.waitFor(() => expect(rgb()).toBe('98 18 38'))
    root.dataset.theme = 'light'
    await nextTick()
    expect(rgb()).toBe('98 18 38')
    artwork.value = 'data:image/png;base64,bmV4dA=='
    await nextTick()
    expect(rgb()).toBe('')
    canvas.getImageData.mockImplementationOnce(() => { throw new DOMException('tainted', 'SecurityError') })
    simulateLoad()
    artist.value = false
    await nextTick()
    await vi.waitFor(() => expect(canvas.drawImage).toHaveBeenCalledTimes(2))
    expect(rgb()).toBe('')
    root.querySelector<HTMLImageElement>('img')!.dispatchEvent(new Event('load'))
    expect(canvas.drawImage).toHaveBeenCalledTimes(2)
  } finally {
    app.unmount()
  }
})
