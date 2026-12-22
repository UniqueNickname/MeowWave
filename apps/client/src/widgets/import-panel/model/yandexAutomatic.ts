import type { ImportItemInput, ImportPreviewResult, YandexAnalysisInput } from '../../../shared/platform/imports'
import type { ImportJob, ImportLookupRow } from './importJobTypes'
import type { MissingChoice, ProviderCooldowns } from './missingLookup'
import { analyzeYandexImport } from '../../../shared/platform/imports'
import { waitForForegroundPlayback } from '../../../shared/platform/playbackPriority'
import { publishChoice } from './importJobChoices'
import { lookupMissingTrack, sameRecording } from './missingLookup'
import { artistKey, recordYandexTiming } from './yandexTiming'

export type YandexStage = 'artist' | 'track' | 'publish'
interface Worker {
  current: () => boolean
  checkpoint: () => Promise<boolean>
  status: (line: string, artist: string, stage: YandexStage) => void
  beforePublish: () => Promise<boolean>
  append: () => Promise<boolean>
  cooldowns: ProviderCooldowns
}

const nameKey = artistKey
const versionWords = /\b(?:live|remix|cover|karaoke|acoustic|instrumental|demo|edit|remaster(?:ed)?|extended|nightcore|slowed|sped)\b/giu
function versions(title: string) {
  return [...new Set(Array.from(title.matchAll(versionWords), match => match[0]!.toLowerCase()))].sort().join('|')
}
function albumRank(type?: string | null) {
  return type === 'album' ? 0 : type === 'ep' ? 1 : type === 'single' ? 2 : 3
}
function bestFallback(choices: MissingChoice[], item: ImportItemInput, album?: string) {
  return choices.filter(choice => sameRecording(item, choice.title, choice.artists, choice.length)
    && versions(choice.title) === versions(item.title ?? '')
    && !choice.versionHint).sort((a, b) =>
    albumRank(a.releaseType) - albumRank(b.releaseType)
    || Number(nameKey(b.album ?? '') === nameKey(album ?? '')) - Number(nameKey(a.album ?? '') === nameKey(album ?? '')),
  )[0]
}

async function prepareArtist(job: ImportJob, input: YandexAnalysisInput, worker: Worker) {
  const key = nameKey(input.artist)
  if (job.yandexAnalyzed?.[key]) return true
  const start = performance.now()
  const finished = await analyzeArtistSteps(input, worker)
  if (!worker.current()) return false
  recordYandexTiming(job, 'artist', performance.now() - start)
  if (!finished) return false
  job.yandexAnalyzed = { ...job.yandexAnalyzed, [key]: true }
  return worker.checkpoint()
}

async function analyzeArtistSteps(input: YandexAnalysisInput, worker: Worker) {
  // Each server step persists a checkpoint. The guard detects an interrupted
  // or broken API rather than allowing an unbounded loop.
  let attempts = 0
  let state = ''
  for (let i = 0; i < 7000 && worker.current(); i++) {
    if (!await waitForForegroundPlayback(worker.current)) return false
    try {
      const result = await analyzeYandexImport(input)
      if (!worker.current()) return false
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

async function indexedChoice(job: ImportJob, input: YandexAnalysisInput, item: ImportItemInput, worker: Worker): Promise<{ choice?: MissingChoice; partial: boolean }> {
  for (let attempt = 0; attempt < 2 && worker.current(); attempt++) {
    if (!await waitForForegroundPlayback(worker.current)) return { partial: true }
    const result = await analyzeYandexImport({
      ...input, track: { title: item.title ?? '', artists: item.artists ?? [],
        duration_ms: item.duration_ms, album: job.sourceAlbums?.[item.line_id] },
    })
    if (!worker.current()) return { partial: true }
    if (result.needs_analysis) {
      const analyzed = { ...job.yandexAnalyzed }
      delete analyzed[nameKey(input.artist)]
      job.yandexAnalyzed = analyzed
      worker.status(item.line_id, input.artist, 'artist')
      if (!await prepareArtist(job, input, worker)) return { partial: true }
      worker.status(item.line_id, input.artist, 'track')
      continue
    }
    const chosen = result.choice
    if (chosen) return { partial: Boolean(result.partial), choice: { kind: 'discovery', id: chosen.id, title: chosen.title,
      artists: chosen.artists, length: chosen.duration_ms, album: chosen.album,
      releaseType: chosen.release_type } }
    return { partial: Boolean(result.partial) }
  }
  return { partial: true }
}

type PreviewItem = ImportPreviewResult['preview']['items'][number]
function localChoice(item: PreviewItem, chosen?: MissingChoice) {
  const options = [...(item.recording ? [item.recording] : []), ...(item.candidates ?? [])]
  return options.find(candidate => sameRecording(item.payload, candidate.title, candidate.artists.map(artist => artist.name), candidate.duration_ms)
    && versions(candidate.title) === versions(item.payload.title ?? '')
    && (!chosen || (chosen.album && nameKey(candidate.metadata?.album_title ?? '') === nameKey(chosen.album))))
}

async function processRow(job: ImportJob, item: PreviewItem, worker: Worker): Promise<'imported' | 'missing' | 'unavailable'> {
  const line = item.line_id
  const artist = item.payload.artists?.[0]
  if (!artist || !item.payload.title || !job.report) return 'missing'
  const inputs = Array.from(new Set(item.payload.artists ?? []), artist => ({ job_id: job.id, preview_id: job.report!.preview.id, artist }))
  const analyzed: YandexAnalysisInput[] = []
  for (const input of inputs) {
    if (!worker.current()) return 'unavailable'
    worker.status(line, input.artist, 'artist')
    if (await prepareArtist(job, input, worker)) analyzed.push(input)
  }
  if (!worker.current()) return 'unavailable'
  worker.status(line, artist, 'track')
  let row = job.rows[line]
  if (row?.recordingId) return 'imported'
  if (!row?.pending) {
    let choice: MissingChoice | undefined
    let partial = analyzed.length !== inputs.length
    for (const input of analyzed) {
      try {
        const result = await indexedChoice(job, input, item.payload, worker)
        partial ||= result.partial
        const candidate = result.choice
        if (candidate && (!choice || albumRank(candidate.releaseType) < albumRank(choice.releaseType))) choice = candidate
      } catch { partial = true }
      if (!worker.current()) return 'unavailable'
    }
    if (!worker.current()) return 'unavailable'
    const local = localChoice(item, choice)
    if (local) {
      job.rows = { ...job.rows, [line]: { choices: [], partial: false, recordingId: local.id, automatic: true } }
      return 'imported'
    }
    if (!choice) {
      const lookup = await lookupMissingTrack(item.payload, job.sourceAlbums?.[line], worker.cooldowns, worker.current, true)
      if (!worker.current()) return 'unavailable'
      partial ||= lookup.partial
      choice = bestFallback(lookup.choices, item.payload, job.sourceAlbums?.[line])
      if (!choice) {
        const fallback = localChoice(item)
        if (fallback) {
          job.rows = { ...job.rows, [line]: { choices: [], partial: false, recordingId: fallback.id, automatic: true } }
          return 'imported'
        }
        job.rows = { ...job.rows, [line]: { choices: [], partial, failed: partial, automatic: true } }
        return partial ? 'unavailable' : 'missing'
      }
    }
    row = { choices: [choice], partial, automatic: true, pending: { choice, operationId: crypto.randomUUID() } }
    job.rows = { ...job.rows, [line]: row }
  }
  worker.status(line, artist, 'publish')
  if (!await worker.checkpoint() || !await worker.beforePublish() || !worker.current()) return 'unavailable'
  let published: ImportLookupRow = await publishChoice(row, item.payload, worker.current)
  if (!worker.current()) return 'unavailable'
  // One bounded retry, preserving the same durable choice.
  if (!published.recordingId && row.pending && !published.disabled && await worker.beforePublish() && worker.current()) {
    published = await publishChoice(row, item.payload, worker.current)
  }
  if (!worker.current()) return 'unavailable'
  job.rows = { ...job.rows, [line]: published }
  if (published.recordingId) return 'imported'
  const fallback = localChoice(item)
  if (fallback) {
    job.rows[line] = { choices: [], partial: false, recordingId: fallback.id, automatic: true }
    return 'imported'
  }
  return 'unavailable'
}

export async function runYandexAutomatic(job: ImportJob, worker: Worker) {
  for (const item of job.report?.preview.items ?? []) {
    if (!worker.current()) return
    if (item.state === 'duplicate' || job.yandexDone?.[item.line_id]) continue
    const start = performance.now()
    const priorArtistMs = job.yandexTiming?.artistMs ?? 0
    const result = await processRow(job, item, worker)
    if (!worker.current()) return
    job.yandexDone = { ...job.yandexDone, [item.line_id]: result }
    const artistMs = (job.yandexTiming?.artistMs ?? 0) - priorArtistMs
    recordYandexTiming(job, 'track', performance.now() - start - artistMs)
    if (result !== 'imported') job.selected = { ...job.selected, [item.line_id]: '' }
    if (!await worker.checkpoint()) return
    if (result === 'imported' && !await worker.append()) return
  }
}
