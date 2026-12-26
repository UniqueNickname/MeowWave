import type { Ref } from 'vue'
import type { LocalAudioDiagnosticEvent, LocalAudioDiagnosticPhase, LocalAudioDiagnosticRow, LocalAudioDiagnosticStage, ScanRow } from '../../../shared/platform'
import type { AudioCandidate } from './localAudioMatching'
import { onScopeDispose, ref, watch } from 'vue'
import { localAudioScan } from '../../../shared/platform'
import { albumTitleKey, audioCreditNames, audioNameKey, strictAudioReasons, trackTitleKey } from './localAudioMatching'

export type LogMatch = (stage: LocalAudioDiagnosticStage, code: string, count?: number, candidate?: AudioCandidate) => void

function candidateLabel(candidate: AudioCandidate) {
  return {
    title: candidate.title, artists: candidate.artists, album: candidate.album,
    duration_ms: candidate.duration, provider: candidate.provider, evidence: candidate.evidence,
    title_key: trackTitleKey(candidate.title),
    credit_keys: audioCreditNames(candidate.title, candidate.artists).map(audioNameKey),
    album_key: albumTitleKey(candidate.album ?? ''),
  }
}

export function localAudioKeys(row: ScanRow) {
  const title = row.tags?.title ?? ''
  return {
    title: trackTitleKey(title),
    artists: audioCreditNames(title, row.tags?.artists ?? []).map(audioNameKey),
    album: albumTitleKey(row.tags?.album ?? ''),
  }
}

/** Counts are observations of independent predicates, not exclusive outcomes. */
export function logCandidates(log: LogMatch | undefined, row: ScanRow, stage: LocalAudioDiagnosticStage, candidates: AudioCandidate[]) {
  if (!log) return
  log(stage, 'CANDIDATES', candidates.length)
  const reasons = new Map<string, { count: number; sample: AudioCandidate; differences: number; delta: number }>()
  for (const candidate of candidates) {
    let codes: string[]
    try { codes = strictAudioReasons(row, candidate) } catch { continue }
    const delta = row.tags?.duration_ms && candidate.duration ? Math.abs(row.tags.duration_ms - candidate.duration) : Infinity
    for (const code of codes) {
      const prior = reasons.get(code)
      if (prior) {
        prior.count++
        // Report the closest candidate rather than the first unrelated track
        // of a long album. Counts and actual matching decisions are unchanged.
        if (codes.length < prior.differences || codes.length === prior.differences && delta < prior.delta) {
          prior.sample = candidate
          prior.differences = codes.length
          prior.delta = delta
        }
      } else reasons.set(code, { count: 1, sample: candidate, differences: codes.length, delta })
    }
  }
  for (const [code, reason] of reasons) log(stage, code, reason.count, reason.sample)
}

export function collectLocalAudioEvents(events: LocalAudioDiagnosticEvent[]): LogMatch {
  return (stage, code, count, candidate) => {
    try {
      events.push({ at: new Date().toISOString(), stage, code, count, ...(candidate ? { candidate: candidateLabel(candidate) } : {}) })
      if (events.length > 24) events.shift()
    } catch { /* A diagnostic cannot change the matching outcome. */ }
  }
}

/** Best-effort, profile-owned. Never sends diagnostics when native debugging is disabled. */
export function useLocalAudioDiagnostics(selection: Readonly<Ref<string | undefined>>) {
  const path = ref<string>()
  const failed = ref(false)
  let generation = 0
  let pending: Promise<void> = Promise.resolve()
  let writes: Promise<void> = Promise.resolve()

  async function send(id: string, rows?: LocalAudioDiagnosticRow[], phase?: LocalAudioDiagnosticPhase) {
    const stamp = generation
    try {
      const response = await localAudioScan({ operation: 'diagnostics', id, rows, phase })
      if (stamp === generation && selection.value === id && response.kind === 'diagnostics') {
        path.value = response.path ?? undefined
        failed.value = response.failed
      }
    } catch {
      if (stamp === generation && selection.value === id && path.value) failed.value = true
    }
  }

  watch(selection, (id) => {
    generation++
    path.value = undefined
    failed.value = false
    pending = id ? send(id) : Promise.resolve()
    writes = pending
  }, { flush: 'sync', immediate: true })
  onScopeDispose(() => { generation++; path.value = undefined })

  async function enabled(id: string) {
    await pending
    return selection.value === id && !!path.value
  }

  async function record(id: string, rows?: LocalAudioDiagnosticRow[], phase?: LocalAudioDiagnosticPhase) {
    if (selection.value !== id || !path.value) return
    writes = writes.then(async () => {
      if (selection.value === id && path.value) await send(id, rows, phase)
    })
    await writes
  }

  return { path, failed, enabled, record }
}
