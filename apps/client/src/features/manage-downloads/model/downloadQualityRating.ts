import type { DownloadFileDetails } from '../../../shared/platform/downloads'
import type { downloadAudioQuality } from './downloadAudioQuality'

const toneByRating = {
  hiRes: 'purple',
  cd: 'purple',
  lossless: 'purple',
  excellent: 'green',
  veryGood: 'yellow',
  good: 'yellow',
  acceptable: 'orange',
  average: 'orange',
  low: 'red',
  veryLow: 'red',
} as const

type Rating = keyof typeof toneByRating
type Quality = NonNullable<ReturnType<typeof downloadAudioQuality>>

// Use the highest listed threshold reached by the measured bitrate, not the
// nearest nominal encoder setting. Below the table, leave the rating unknown.
const thresholds: Readonly<Record<string, ReadonlyArray<readonly [number, Rating]>>> = {
  MP3: [[256, 'excellent'], [192, 'veryGood'], [160, 'acceptable'], [128, 'average'], [96, 'low'], [64, 'veryLow']],
  AAC: [[192, 'excellent'], [160, 'veryGood'], [128, 'good'], [96, 'acceptable']],
  OPUS: [[128, 'excellent'], [96, 'good']],
  OGG: [[320, 'excellent'], [160, 'veryGood']],
}

export function downloadQualityRating(quality: Quality, audio: DownloadFileDetails['audio'] | undefined) {
  let rating: Rating | undefined
  if ('kbps' in quality && quality.kbps !== undefined) {
    const kbps = quality.kbps
    rating = thresholds[quality.format]?.find(([minimum]) => kbps >= minimum)?.[1]
  }
  else if (quality.format === 'FLAC') {
    rating = (audio?.bit_depth ?? 0) >= 24 && (audio?.sample_rate ?? 0) >= 96_000
      ? 'hiRes'
      : audio?.bit_depth === 16 && audio.sample_rate === 44_100 ? 'cd' : 'lossless'
  }
  else {
    rating = 'lossless'
  }
  return rating === undefined ? undefined : { rating, tone: toneByRating[rating] }
}
