import type { ImportConfirmResult } from '../../../shared/platform'
import type { ImportJob } from './importJobTypes'
import { confirmImport } from '../../../shared/platform/imports'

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
  if (!await writer.checkpoint() || !writer.current()) return false
  try {
    const result = await confirmImport(job.yandexCreateRequest)
    if (!writer.current()) return false
    return saveResult(job, result, writer)
  } catch (reason) {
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
  while (writer.current()) {
    if (!job.yandexRetryRequest) {
      const already = new Set(job.result.imported.map(item => item.line_id))
      const resolutions = Object.entries(job.rows).flatMap(([line, row]) =>
        !already.has(line) && row.recordingId ? [{ line_id: line, recording_id: row.recordingId }] : [])
      if (!resolutions.length) return true
      job.yandexRetryRequest = {
        preview_id: job.result.preview_id, operation_id: crypto.randomUUID(), playlist_id: job.result.playlist.id,
        title: job.title, resolutions, skip: [], also_like: job.alsoLike, retry_yandex: true,
      }
      if (!await writer.checkpoint() || !writer.current()) return false
    }
    const request = job.yandexRetryRequest
    const result = await confirmImport(request)
    const applied = new Set(result.imported.map(item => item.line_id))
    if (!request.resolutions.every(item => applied.has(item.line_id))) throw new Error('Incomplete playlist update')
    if (!writer.current() || !await saveResult(job, result, writer)) return false
  }
  return false
}
