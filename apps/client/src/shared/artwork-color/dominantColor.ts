export type ArtworkColor = readonly [red: number, green: number, blue: number]

interface Bucket {
  pixels: number
  weight: number
  score: number
  red: number
  green: number
  blue: number
}

const hueBuckets = 24
const neutralBuckets = 8
const minimumColoredShare = 0.08

function emptyBucket(): Bucket {
  return { pixels: 0, weight: 0, score: 0, red: 0, green: 0, blue: 0 }
}

/** A small fixed histogram; a representative accent beats a neutral background, not vice versa. */
export function dominantColor(rgba: Uint8ClampedArray): ArtworkColor | null {
  const buckets = Array.from({ length: hueBuckets + neutralBuckets }, emptyBucket)
  let total = 0
  let visible = 0
  for (let i = 0; i + 3 < rgba.length; i += 4) {
    const alpha = rgba[i + 3]
    const red = rgba[i]
    const green = rgba[i + 1]
    const blue = rgba[i + 2]
    if (alpha < 32) continue
    const maximum = Math.max(red, green, blue)
    const chroma = maximum - Math.min(red, green, blue)
    const saturation = maximum ? chroma / maximum : 0
    const colorful = chroma >= 20 && saturation >= 0.2
    let index = hueBuckets + Math.floor(maximum * neutralBuckets / 256)
    if (colorful) {
      const hue = maximum === red ? (green - blue) / chroma
        : maximum === green ? 2 + (blue - red) / chroma : 4 + (red - green) / chroma
      index = Math.floor((hue + 6) % 6 * hueBuckets / 6)
    }
    const bucket = buckets[index]
    bucket.pixels++
    bucket.weight += alpha
    bucket.score += alpha * (colorful ? 0.65 + saturation : 1)
    bucket.red += red * alpha
    bucket.green += green * alpha
    bucket.blue += blue * alpha
    total += alpha
    visible++
  }
  if (!total) return null
  const best = (group: Bucket[]) => group.reduce<Bucket | undefined>((winner, bucket) =>
    !winner || bucket.score > winner.score ? bucket : winner, undefined)
  const accent = best(buckets.slice(0, hueBuckets).filter(bucket =>
    bucket.weight >= total * minimumColoredShare && (visible === 1 || bucket.pixels >= 2)))
  const chosen = accent ?? best(buckets)
  if (!chosen) return null
  return [Math.round(chosen.red / chosen.weight), Math.round(chosen.green / chosen.weight), Math.round(chosen.blue / chosen.weight)]
}
