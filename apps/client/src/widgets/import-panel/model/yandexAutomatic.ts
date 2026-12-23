import type { ImportItemInput, ImportPreviewResult, YandexAnalysisInput } from '../../../shared/platform/imports'
import type { ImportJob, ImportLookupRow } from './importJobTypes'
import type { MissingChoice, ProviderCooldowns } from './missingLookup'
import { analyzeYandexImport } from '../../../shared/platform/imports'
import { waitForForegroundPlayback } from '../../../shared/platform/playbackPriority'
import { analyzeArtistSteps } from './artistImportAnalysis'
import { diagnosticCode, logImport } from './importDiagnostics'
import { publishChoice } from './importJobChoices'
import { playlistTitleMatches, spotifyPrimaryCredit } from './importTitleIdentity'
import { compatiblePlaylistRecording, lookupMissingTrack, sameRecording } from './missingLookup'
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
function bestFallback(choices: MissingChoice[], item: ImportItemInput, album?: string, unindexed?: ReadonlySet<string>) {
  return choices.filter(choice => compatiblePlaylistRecording(item, choice.title, choice.artists, choice.length, choice.album, album, unindexed)
    && versions(choice.title) === versions(item.title ?? '')
    && !choice.versionHint).sort((a, b) =>
    Number(sameRecording(item, b.title, b.artists, b.length)) - Number(sameRecording(item, a.title, a.artists, a.length))
    || albumRank(a.releaseType) - albumRank(b.releaseType)
    || Number(nameKey(b.album ?? '') === nameKey(album ?? '')) - Number(nameKey(a.album ?? '') === nameKey(album ?? '')),
  )[0]
}

async function prepareArtist(job: ImportJob, input: YandexAnalysisInput, worker: Worker, line: string, checkCredits = false) {
  const key = nameKey(input.artist)
  if (job.yandexAnalyzed?.[key] && (!checkCredits || job.yandexArtistPages?.[key] !== undefined)) { logImport(job, 'artist', 'ARTIST_CACHED', line); return true }
  const start = performance.now()
  const finished = await analyzeArtistSteps(input, worker.current, (code) => {
    logImport(job, 'artist', code, line)
    if (code === 'ARTIST_READY' || code === 'ARTIST_NO_PAGE')
      job.yandexArtistPages = { ...job.yandexArtistPages, [key]: code === 'ARTIST_READY' }
  })
  if (!worker.current()) return false
  recordYandexTiming(job, 'artist', performance.now() - start)
  if (!finished) { logImport(job, 'artist', 'ARTIST_INCOMPLETE', line); return false }
  job.yandexAnalyzed = { ...job.yandexAnalyzed, [key]: true }
  return worker.checkpoint()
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
      if (!await prepareArtist(job, input, worker, item.line_id)) return { partial: true }
      worker.status(item.line_id, input.artist, 'track')
      continue
    }
    const chosen = result.choice
    logImport(job, 'track', chosen ? chosen.artists.length < (item.artists?.length ?? 0) ? 'INDEX_PARTIAL_CREDITS' : 'INDEX_MATCH' : result.partial ? 'INDEX_PARTIAL' : 'INDEX_NO_MATCH', item.line_id)
    if (chosen) return { partial: Boolean(result.partial), choice: { kind: 'discovery', id: chosen.id, title: chosen.title,
      artists: chosen.artists, length: chosen.duration_ms, album: chosen.album,
      releaseType: chosen.release_type } }
    return { partial: Boolean(result.partial) }
  }
  return { partial: true }
}

type PreviewItem = ImportPreviewResult['preview']['items'][number]
function localChoice(item: PreviewItem, chosen?: MissingChoice, album?: string, unindexed?: ReadonlySet<string>) {
  const options = [...(item.recording ? [item.recording] : []), ...(item.candidates ?? [])]
  return options.filter(candidate => compatiblePlaylistRecording(item.payload, candidate.title, candidate.artists.map(artist => artist.name), candidate.duration_ms, candidate.metadata?.album_title, album, unindexed)
    && versions(candidate.title) === versions(item.payload.title ?? '')
    && (!chosen || (chosen.album && (spotifyPrimaryCredit(item.payload) ? playlistTitleMatches(candidate.metadata?.album_title ?? '', chosen.album) : nameKey(candidate.metadata?.album_title ?? '') === nameKey(chosen.album)))))
    .sort((a, b) => Number(sameRecording(item.payload, b.title, b.artists.map(artist => artist.name), b.duration_ms))
      - Number(sameRecording(item.payload, a.title, a.artists.map(artist => artist.name), a.duration_ms)))[0]
}

async function processRow(job: ImportJob, item: PreviewItem, worker: Worker): Promise<'imported' | 'missing' | 'unavailable'> {
  const line = item.line_id
  const artist = item.payload.artists?.[0]
  if (!artist || !item.payload.title || !job.report) { logImport(job, 'track', 'MISSING_METADATA', line); return 'missing' }
  const inputs = Array.from(new Set(item.payload.artists ?? []), artist => ({ job_id: job.id, preview_id: job.report!.preview.id, artist }))
  const analyzed: YandexAnalysisInput[] = []
  for (const input of inputs) {
    if (!worker.current()) return 'unavailable'
    worker.status(line, input.artist, 'artist')
    if (!job.yandexAnalyzed?.[nameKey(input.artist)] && (!await worker.checkpoint() || !worker.current())) return 'unavailable'
    if (await prepareArtist(job, input, worker, line, inputs.length > 1)) analyzed.push(input)
  }
  if (!worker.current()) return 'unavailable'
  const missingPages = () => new Set(inputs.map(input => nameKey(input.artist)).filter(key => job.yandexArtistPages?.[key] === false))
  let unindexed = missingPages()
  const album = job.sourceAlbums?.[line]
  worker.status(line, artist, 'track')
  if (!await worker.checkpoint() || !worker.current()) return 'unavailable'
  let row = job.rows[line]
  if (row?.recordingId) return 'imported'
  if (!row?.pending) {
    let choice: MissingChoice | undefined
    let partial = analyzed.length !== inputs.length
    for (const input of [...analyzed].sort((a, b) => Number(unindexed.has(nameKey(b.artist))) - Number(unindexed.has(nameKey(a.artist))))) {
      try {
        const result = await indexedChoice(job, input, item.payload, worker)
        partial ||= result.partial
        const candidate = result.choice
        if (candidate && (!choice || candidate.artists.length > choice.artists.length
          || (candidate.artists.length === choice.artists.length && albumRank(candidate.releaseType) < albumRank(choice.releaseType)))) choice = candidate
      } catch (reason) { logImport(job, 'track', diagnosticCode(reason), line); partial = true }
      if (!worker.current()) return 'unavailable'
    }
    if (!worker.current()) return 'unavailable'
    unindexed = missingPages()
    const local = localChoice(item, choice, album, unindexed)
    if (local) {
      logImport(job, 'track', 'LOCAL_MATCH', line)
      job.rows = { ...job.rows, [line]: { choices: [], partial: false, recordingId: local.id, automatic: true } }
      return 'imported'
    }
    if (!choice) {
      const lookup = await lookupMissingTrack(item.payload, job.sourceAlbums?.[line], worker.cooldowns, worker.current, true,
        (code, provider, count) => logImport(job, 'lookup', code, line, provider, count), unindexed)
      if (!worker.current()) return 'unavailable'
      partial ||= lookup.partial || lookup.disabled === true
      choice = bestFallback(lookup.choices, item.payload, album, unindexed)
      if (!choice) {
        if (lookup.choices.length) logImport(job, 'track', 'CANDIDATES_REJECTED', line, undefined, lookup.choices.length)
        const fallback = localChoice(item, undefined, album, unindexed)
        if (fallback) {
          logImport(job, 'track', 'LOCAL_MATCH', line)
          job.rows = { ...job.rows, [line]: { choices: [], partial: false, recordingId: fallback.id, automatic: true } }
          return 'imported'
        }
        job.rows = { ...job.rows, [line]: { choices: [], partial, failed: partial, automatic: true } }
        return partial ? 'unavailable' : 'missing'
      }
    }
    if (choice.artists.length !== (item.payload.artists?.length ?? 0)) logImport(job, 'track', 'PARTIAL_CREDITS_MATCH', line)
    row = { choices: [choice], partial, automatic: true, pending: { choice, operationId: crypto.randomUUID() } }
    job.rows = { ...job.rows, [line]: row }
  }
  worker.status(line, artist, 'publish')
  if (!await worker.checkpoint() || !await worker.beforePublish() || !worker.current()) return 'unavailable'
  let published: ImportLookupRow = await publishChoice(row, item.payload, worker.current, code => logImport(job, 'publish', code, line))
  if (!worker.current()) return 'unavailable'
  // One bounded retry, preserving the same durable choice.
  if (!published.recordingId && row.pending && !published.disabled && await worker.beforePublish() && worker.current()) {
    published = await publishChoice(row, item.payload, worker.current, code => logImport(job, 'publish', code, line))
  }
  if (!worker.current()) return 'unavailable'
  job.rows = { ...job.rows, [line]: published }
  if (published.recordingId) return 'imported'
  const fallback = localChoice(item, undefined, album, unindexed)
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
    logImport(job, 'track', result === 'imported' ? 'MATCHED' : result === 'missing' ? 'NO_MATCH' : 'UNAVAILABLE', item.line_id)
    const artistMs = (job.yandexTiming?.artistMs ?? 0) - priorArtistMs
    recordYandexTiming(job, 'track', performance.now() - start - artistMs)
    if (result !== 'imported') job.selected = { ...job.selected, [item.line_id]: '' }
    if (!await worker.checkpoint()) return
    if (result === 'imported' && !await worker.append()) return
  }
}
