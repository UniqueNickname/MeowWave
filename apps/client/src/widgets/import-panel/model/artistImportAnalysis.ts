import type { YandexAnalysisInput } from '../../../shared/platform/imports'
import { analyzeYandexImport } from '../../../shared/platform/imports'
import { waitForForegroundPlayback } from '../../../shared/platform/playbackPriority'

export async function analyzeArtistSteps(input: YandexAnalysisInput, current: () => boolean) {
  // Each server step persists a checkpoint. The guard detects an interrupted
  // or broken API rather than allowing an unbounded loop.
  let attempts = 0
  let state = ''
  for (let i = 0; i < 7000 && current(); i++) {
    if (!await waitForForegroundPlayback(current)) return false
    try {
      const result = await analyzeYandexImport(input)
      if (!current()) return false
      if (result.done) return true
      const next = JSON.stringify([result.artists_checked, result.releases_checked, result.needs_analysis])
      attempts = next === state ? attempts + 1 : 0
      state = next
      if (attempts >= 2) return false
    } catch {
      if (++attempts >= 2) return false
    }
  }
  return false
}
