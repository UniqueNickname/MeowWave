import type { YandexAnalysisInput } from '../../../shared/platform/imports'
import { analyzeYandexImport } from '../../../shared/platform/imports'
import { waitForForegroundPlayback } from '../../../shared/platform/playbackPriority'
import { diagnosticCode } from './importDiagnostics'

export async function analyzeArtistSteps(input: YandexAnalysisInput, current: () => boolean, diagnostic?: (code: string) => void) {
  // Each server step persists a checkpoint. The guard detects an interrupted
  // or broken API rather than allowing an unbounded loop.
  let attempts = 0
  let state = ''
  for (let i = 0; i < 7000 && current(); i++) {
    if (!await waitForForegroundPlayback(current)) return false
    try {
      const result = await analyzeYandexImport(input)
      if (!current()) return false
      if (result.done) { diagnostic?.(result.artists_total === 0 ? 'ARTIST_NO_PAGE' : 'ARTIST_READY'); return true }
      const next = JSON.stringify([result.artists_checked, result.releases_checked, result.needs_analysis])
      attempts = next === state ? attempts + 1 : 0
      state = next
      if (attempts >= 2) { diagnostic?.('ARTIST_ANALYSIS_STALLED'); return false }
    } catch (reason) {
      diagnostic?.(diagnosticCode(reason))
      if (++attempts >= 2) return false
    }
  }
  return false
}
