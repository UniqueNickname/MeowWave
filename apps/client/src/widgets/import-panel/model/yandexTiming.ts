import type { ImportJob } from './importJobTypes'

export const artistKey = (value: string) => value.normalize('NFKC').trim().toLowerCase()

export function recordYandexTiming(job: ImportJob, stage: 'artist' | 'track', elapsedMs: number) {
  const timing = job.yandexTiming ?? { artistMs: 0, artists: 0, trackMs: 0, tracks: 0 }
  const elapsed = Math.max(0, elapsedMs)
  job.yandexTiming = stage === 'artist'
    ? { ...timing, artistMs: timing.artistMs + elapsed, artists: timing.artists + 1 }
    : { ...timing, trackMs: timing.trackMs + elapsed, tracks: timing.tracks + 1 }
}

export function estimateYandexMinutes(job: ImportJob): number | undefined {
  if (!job.report) return undefined
  const pending = job.report.preview.items.filter(item => item.state !== 'duplicate' && !job.yandexDone?.[item.line_id])
  if (!pending.length) return 0
  const artists = new Set(pending.flatMap(item => item.payload.artists ?? []).map(artistKey)
    .filter(key => key && !job.yandexAnalyzed?.[key]))
  const timing = job.yandexTiming
  // Older checkpoints mix both costs. Relearn instead of extrapolating them.
  if (!timing?.tracks || (artists.size && !timing.artists)) return undefined
  const trackCost = timing.trackMs / timing.tracks * pending.length
  const artistCost = artists.size ? timing.artistMs / timing.artists * artists.size : 0
  return Math.max(1, Math.ceil((trackCost + artistCost) / 60000))
}
