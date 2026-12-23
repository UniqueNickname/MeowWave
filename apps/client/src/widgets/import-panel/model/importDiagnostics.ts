import type { ImportJob } from './importJobTypes'

export type ImportDiagnosticStage = 'job' | 'preview' | 'artist' | 'track' | 'lookup' | 'publish' | 'create_playlist' | 'append_playlist' | 'confirm' | 'checkpoint'

export interface ImportDiagnostic {
  at: string
  stage: ImportDiagnosticStage
  code: string
  line?: string
  provider?: string
  count?: number
}

export interface ImportDiagnostics {
  job: ImportDiagnostic[]
  lines: Record<string, ImportDiagnostic[]>
}

const diagnosticCodePattern = /^[A-Z][A-Z0-9_]{2,63}$/

export function diagnosticCode(reason: unknown): string {
  const code = typeof reason === 'string' ? reason : reason && typeof reason === 'object' && 'code' in reason ? reason.code : undefined
  // Never persist raw exception text, response bodies, tokens or URLs.
  if (typeof code === 'string' && diagnosticCodePattern.test(code)) return code
  if (reason instanceof Error && reason.message === 'Incomplete playlist update') return 'INCOMPLETE_PLAYLIST_UPDATE'
  return 'UNEXPECTED_ERROR'
}

export function logImport(job: ImportJob, stage: ImportDiagnosticStage, code: string, line?: string, provider?: string, count?: number) {
  const event: ImportDiagnostic = { at: new Date().toISOString(), stage, code, ...(line ? { line } : {}), ...(provider ? { provider } : {}), ...(count === undefined ? {} : { count }) }
  job.diagnostics ??= { job: [], lines: {} }
  const events = line ? (job.diagnostics.lines[line] ??= []) : job.diagnostics.job
  events.push(event)
  const limit = line ? 24 : 64
  if (events.length > limit) events.splice(0, events.length - limit)
  return event
}

export function logFailure(job: ImportJob, stage: ImportDiagnosticStage, reason: unknown, line?: string) {
  job.lastFailure = logImport(job, stage, diagnosticCode(reason), line)
}

export type DiagnosticRowState = 'imported' | 'missing' | 'unavailable' | 'pending_append' | 'skipped' | 'duplicate' | 'pending' | 'ready'

export function diagnosticRows(job: ImportJob) {
  const imported = new Set(job.result?.imported.map(item => item.line_id) ?? [])
  const unresolved = new Set(job.result?.unresolved ?? [])
  const skipped = new Set(job.result?.skipped ?? [])
  const preview = new Map(job.report?.preview.items.map(item => [item.line_id, item]) ?? [])
  return job.items.map((item, index) => {
    const line = item.line_id
    const lookup = job.rows[line]
    const outcome = job.yandexDone?.[line]
    let state: DiagnosticRowState = 'pending'
    if (imported.has(line)) state = 'imported'
    else if (preview.get(line)?.state === 'duplicate') state = 'duplicate'
    else if (outcome === 'missing') state = 'missing'
    else if (outcome === 'unavailable') state = 'unavailable'
    else if (outcome === 'imported' || (job.autoYandex && lookup?.recordingId)) state = 'pending_append'
    else if (!job.autoYandex) {
      if (job.selected[line] === '' || (job.phase === 'completed' && skipped.has(line))) state = 'skipped'
      else if (unresolved.has(line) || (lookup && !lookup.recordingId && !lookup.pending && !lookup.choices.length)) state = lookup?.partial || lookup?.failed || lookup?.disabled ? 'unavailable' : 'missing'
      else if (job.selected[line] || lookup?.recordingId || preview.get(line)?.state === 'exact') state = 'ready'
    }
    const events = job.diagnostics?.lines[line] ?? []
    return { line, position: index + 1, title: item.title ?? '', artists: item.artists ?? [], album: job.sourceAlbums?.[line], state, events }
  })
}

export function unresolvedDiagnosticRows(job: ImportJob) {
  return diagnosticRows(job).filter(row => ['missing', 'unavailable', 'pending_append', 'skipped'].includes(row.state))
}
