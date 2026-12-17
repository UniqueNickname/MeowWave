import type { ArtworkColor } from './dominantColor'
import { dominantColor } from './dominantColor'

const edge = 64
const maxPixels = 16 * 1024 * 1024
const maxEntries = 32
const maxKeyUnits = 1024 * 1024 // At most about 2 MiB of retained UTF-16 version keys.
const maxPending = 2

/** Read an already loaded element. Never create an Image, set src, or retry a network request. */
export function sampleLoadedArtwork(image: HTMLImageElement): ArtworkColor | null {
  const { naturalWidth, naturalHeight } = image
  if (!image.complete || !naturalWidth || !naturalHeight || naturalWidth * naturalHeight > maxPixels) return null
  try {
    const ratio = Math.min(1, edge / Math.max(naturalWidth, naturalHeight))
    const canvas = image.ownerDocument.createElement('canvas')
    canvas.width = Math.max(1, Math.round(naturalWidth * ratio))
    canvas.height = Math.max(1, Math.round(naturalHeight * ratio))
    const context = canvas.getContext('2d', { willReadFrequently: true })
    if (!context) return null
    context.drawImage(image, 0, 0, canvas.width, canvas.height)
    return dominantColor(context.getImageData(0, 0, canvas.width, canvas.height).data)
  } catch {
    // Canvas security/decoder failures must preserve the existing theme fallback.
    return null
  }
}

export function createArtworkColorCache() {
  const values = new Map<string, ArtworkColor | null>()
  const pending = new Map<string, Promise<ArtworkColor | null>>()
  let keyUnits = 0
  return (version: string, sample: () => ArtworkColor | null) => {
    if (values.has(version)) {
      const value = values.get(version) ?? null
      values.delete(version)
      values.set(version, value)
      return Promise.resolve(value)
    }
    const existing = pending.get(version)
    if (existing) return existing
    if (pending.size >= maxPending) return Promise.resolve(null)
    const promise = Promise.resolve().then(sample).catch(() => null).then((value) => {
      if (version.length <= maxKeyUnits) {
        values.set(version, value)
        keyUnits += version.length
        while (values.size > maxEntries || keyUnits > maxKeyUnits) {
          const oldest = values.keys().next().value
          if (oldest === undefined) break
          keyUnits -= oldest.length
          values.delete(oldest)
        }
      }
      return value
    }).finally(() => { pending.delete(version) })
    pending.set(version, promise)
    return promise
  }
}

const readColor = createArtworkColorCache()

/** The displayed URL (including data bytes or revision query) identifies the artwork version. */
export function loadedArtworkColor(image: HTMLImageElement, version: string) {
  return readColor(version, () => sampleLoadedArtwork(image))
}
