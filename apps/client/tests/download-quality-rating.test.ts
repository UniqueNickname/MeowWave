import { describe, expect, it } from 'vitest'
import { downloadAudioQuality } from '../src/features/manage-downloads/model/downloadAudioQuality'
import { downloadQualityRating } from '../src/features/manage-downloads/model/downloadQualityRating'

describe('download badge quality rating', () => {
  it.each([
    ['AAC', 320, 'excellent', 'green'],
    ['AAC', 256, 'excellent', 'green'],
    ['AAC', 192, 'excellent', 'green'],
    ['AAC', 160, 'veryGood', 'yellow'],
    ['AAC', 128, 'good', 'yellow'],
    ['AAC', 96, 'acceptable', 'orange'],
    ['MP3', 320, 'excellent', 'green'],
    ['MP3', 256, 'excellent', 'green'],
    ['MP3', 192, 'veryGood', 'yellow'],
    ['MP3', 160, 'acceptable', 'orange'],
    ['MP3', 128, 'average', 'orange'],
    ['MP3', 96, 'low', 'red'],
    ['MP3', 64, 'veryLow', 'red'],
    ['OPUS', 192, 'excellent', 'green'],
    ['OPUS', 160, 'excellent', 'green'],
    ['OPUS', 128, 'excellent', 'green'],
    ['OPUS', 96, 'good', 'yellow'],
    ['OGG', 320, 'excellent', 'green'],
    ['OGG', 160, 'veryGood', 'yellow'],
    ['MP3', 164, 'acceptable', 'orange'],
  ])('classifies %s %d as %s (%s)', (format, kbps, rating, tone) => {
    expect(downloadQualityRating({ format, kbps }, undefined)).toEqual({ rating, tone })
  })

  it.each([
    ['flac', 'flac', 96_000, 24, 'hiRes'],
    ['flac', 'flac', 44_100, 16, 'cd'],
    ['flac', 'flac', 44_100, undefined, 'lossless'],
    ['flac', 'flac', 96_000, undefined, 'lossless'],
    ['m4a', 'alac', 96_000, 24, 'lossless'],
    ['wav', 'pcm', 44_100, 16, 'lossless'],
  ])('classifies %s/%s at %d Hz and %s bits without inferring missing measurements', (container, codec, sample_rate, bit_depth, rating) => {
    const audio = { container, codec, sample_rate, bit_depth, bitrate: null }
    const quality = downloadAudioQuality(audio)!
    expect(downloadQualityRating(quality, audio)).toEqual({ rating, tone: 'purple' })
  })

  it('does not rate measurements below a codec’s lowest listed bitrate', () => {
    expect(downloadQualityRating({ format: 'MP3', kbps: 48 }, undefined)).toBeUndefined()
    expect(downloadQualityRating({ format: 'OPUS', kbps: 71 }, undefined)).toBeUndefined()
  })
})
