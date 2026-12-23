import type { ImportConfirmResult } from '../../../shared/platform'
import type { ImportConfirmation } from '../../../shared/platform/imports'
import type { ImportJob } from './importJobTypes'
import { confirmImport } from '../../../shared/platform/imports'
import { diagnosticCode, logFailure, logImport } from './importDiagnostics'

interface Writer {
  current: () => boolean
  checkpoint: () => Promise<boolean>
  published: () => Promise<void>
}

async function saveResult(job: ImportJob, result: ImportConfirmResult, writer: Writer) {
  const failed = [...new Set([...(job.result?.like_failed ?? []), ...(result.like_failed ?? [])])]
  job.result = { ...result, ...(failed.length ? { like_failed: failed } : {}) }
  job.yandexRetryRequest = undefined
  if (!await writer.checkpoint() || !writer.current()) return false
  try {
    await writer.published()
    job.syncFailed = false
  } catch {
    // The server already committed; sync can recover independently.
    if (writer.current()) job.syncFailed = true
  }
  return writer.current()
}

/** Create the destination before the first expensive artist analysis. */
export async function ensureYandexPlaylist(job: ImportJob, writer: Writer) {
  if (job.result) return true
  if (!job.report) return false
  job.yandexCreateRequest ??= {
    preview_id: job.report.preview.id, operation_id: crypto.randomUUID(), playlist_id: job.playlistId,
    title: job.title, resolutions: [],
    skip: job.report.preview.items.filter(item => item.state !== 'duplicate').map(item => item.line_id),
    also_like: job.alsoLike,
  }
  logImport(job, 'create_playlist', 'STARTED')
  if (!await writer.checkpoint() || !writer.current()) return false
  try {
    const result = await confirmImport(job.yandexCreateRequest)
    if (!writer.current()) return false
    logImport(job, 'create_playlist', 'PLAYLIST_CREATED')
    return saveResult(job, result, writer)
  } catch (reason) {
    if (writer.current()) logFailure(job, 'create_playlist', reason)
    if (writer.current() && (reason === 'IMPORT_PREVIEW_EXPIRED' || reason === 'IMPORT_PREVIEW_NOT_FOUND')) {
      job.yandexCreateRequest = undefined
      job.report = null
    }
    throw reason
  }
}

/** Replay a pending request first; append only rows not already in the playlist. */
export async function appendYandexPlaylist(job: ImportJob, writer: Writer): Promise<boolean> {
  if (!job.result) return false
  let rekeyed = false
  while (writer.current()) {
    if (!job.yandexRetryRequest) {
      rekeyed = false
      const already = new Set(job.result.imported.map(item => item.line_id))
      const resolutions = Object.entries(job.rows).flatMap(([line, row]) =>
        !already.has(line) && row.recordingId ? [{ line_id: line, recording_id: row.recordingId }] : []).slice(0, 1)
      if (!resolutions.length) return true
      job.yandexRetryRequest = {
        preview_id: job.result.preview_id, operation_id: crypto.randomUUID(), playlist_id: job.result.playlist.id,
        title: job.title, resolutions, skip: [], also_like: job.alsoLike, retry_yandex: true,
      }
    }
    const request: ImportConfirmation = job.yandexRetryRequest
    const line = request.resolutions[0]?.line_id
    logImport(job, 'append_playlist', 'STARTED', line)
    if (!await writer.checkpoint() || !writer.current()) return false
    try {
      const result = await confirmImport(request)
      const applied = new Set(result.imported.map(item => item.line_id))
      if (!request.resolutions.every(item => applied.has(item.line_id))) throw new Error('Incomplete playlist update')
      if (!writer.current()) return false
      for (const item of request.resolutions) logImport(job, 'append_playlist', 'ADDED_TO_PLAYLIST', item.line_id)
      if (!await saveResult(job, result, writer)) return false
      rekeyed = false
    } catch (reason) {
      if (!writer.current()) return false
      // A genuine mismatch means the saved key belongs to a different
      // request. The server validates already-imported line identity and
      // current playlist content, so a single new key cannot duplicate rows.
      if (diagnosticCode(reason) === 'IDEMPOTENCY_MISMATCH' && !rekeyed) {
        rekeyed = true
        logImport(job, 'append_playlist', 'IDEMPOTENCY_REKEY', line)
        job.yandexRetryRequest = { ...request, operation_id: crypto.randomUUID() }
        if (!await writer.checkpoint()) return false
        continue
      }
      // TRACK_NOT_FOUND is a server-side transactional rejection: nothing
      // was appended. Never discard a receipt after uncertain network failure.
      if (diagnosticCode(reason) === 'TRACK_NOT_FOUND' && line) {
        job.yandexRetryRequest = undefined
        if (request.resolutions.length === 1) {
          logImport(job, 'append_playlist', 'TRACK_NOT_FOUND', line)
          const row = job.rows[line]
          if (row) job.rows[line] = { ...row, recordingId: undefined, failed: true }
          job.yandexDone = { ...job.yandexDone, [line]: 'unavailable' }
          job.selected = { ...job.selected, [line]: '' }
        } else logImport(job, 'append_playlist', 'SPLIT_FAILED_BATCH')
        if (!await writer.checkpoint()) return false
        continue
      }
      logFailure(job, 'append_playlist', reason, line)
      throw reason
    }
  }
  return false
}
