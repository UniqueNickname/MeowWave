import type { CatalogTrack, ImportItemInput, ScanPage, ScanRow } from '../../../shared/platform'
import type { YandexAnalysisInput, YandexAnalysisResult } from '../../../shared/platform/imports'
import type { LogMatch } from './localAudioDiagnostics'
import type { AudioCandidate, AudioMatch } from './localAudioMatching'
import { importMetadataPlan, previewImport, readCatalogSearchPage } from '../../../shared/platform'
import { readDiscoveryTrackStates } from '../../../shared/platform/catalog'
import { importDiscoveryRecording } from '../../../shared/platform/discovery'
import { analyzeYandexImport } from '../../../shared/platform/imports'
import { waitForForegroundPlayback } from '../../../shared/platform/playbackPriority'
import { analyzeArtistSteps } from './artistImportAnalysis'
import { diagnosticCode } from './importDiagnostics'
import { createSavedCreditHydrator, savedEquivalentCandidate } from './localAudioAlbums'
import { logCandidates } from './localAudioDiagnostics'
import { albumTitleKey, audioCreditNames, audioNameKey, compatibleAudioDuration, editionAudioSuggestion, sameAudioCredits, sameAudioVersion, strictAudioMatch, sufficientAudioTags } from './localAudioMatching'

type Selection = NonNullable<YandexAnalysisResult['choice']>
export interface FileAnalysisStatus { stage: 'artist' | 'track' | 'publish'; name: string }

const invalid = /[\p{Cc}\u2028-\u202E\u2066-\u2069]/gu
const text = (value: string, limit: number) => [...value.replace(invalid, ' ').trim()].slice(0, limit).join('')
const uuid = /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i
const PUBLISH_INTERVAL = 6500

/** The server receives selected tag metadata only, never path, filename, digest or audio. */
export function localAudioImportItem(row: ScanRow, index: number): ImportItemInput | undefined {
  if (!sufficientAudioTags(row) || row.issues.includes('duplicate')) return undefined
  const tags = row.tags!
  const title = text(tags.title!, 300)
  const artists = [...new Set(audioCreditNames(tags.title!, tags.artists).map(name => text(name, 128)).filter(Boolean))].slice(0, 20)
  const duration_ms = tags.duration_ms!
  if (!title || !artists.length || !Number.isSafeInteger(duration_ms) || duration_ms <= 0 || duration_ms > 86_400_000) return undefined
  return { line_id: `audio-${index}`, title, artists, duration_ms }
}

function candidateOf(choice: Selection): AudioCandidate {
  return {
    id: choice.id, kind: 'discovery', title: choice.title, artists: choice.artists,
    duration: choice.duration_ms, album: choice.album, provider: choice.source, evidence: 'discography',
  }
}

function safeFileChoice(row: ScanRow, candidate: AudioCandidate, partial: boolean, log?: LogMatch) {
  const tags = row.tags!
  if (!compatibleAudioDuration(row, candidate)) { log?.('ai', 'DURATION_MISMATCH', 1, candidate); return false }
  if (!sameAudioVersion(candidate, { title: tags.title! })) { log?.('ai', 'VERSION_MISMATCH', 1, candidate); return false }
  // A tagged edition must not be silently changed to another album/single.
  if (tags.album?.trim() && (!candidate.album || albumTitleKey(candidate.album) !== albumTitleKey(tags.album))) { log?.('ai', 'ALBUM_MISMATCH', 1, candidate); return false }
  if (strictAudioMatch(row, candidate)) { log?.('ai', 'STRICT_MATCH', 1, candidate); return true }
  // A server-selected localized title can use AI and a corroborated tagged
  // album, but an incomplete index or different credits cannot auto-bind audio.
  const compatible = !partial && !!tags.album?.trim() && sameAudioCredits(row, candidate)
  log?.('ai', compatible ? 'LOCALIZED_TITLE_ACCEPTED' : partial ? 'PARTIAL_INDEX_CANNOT_CONFIRM' : !tags.album?.trim() ? 'ALBUM_TAG_REQUIRED' : 'CREDIT_MISMATCH', 1, candidate)
  return compatible
}

function delay(ms: number, signal: AbortSignal) {
  if (ms <= 0 || signal.aborted) return Promise.resolve()
  return new Promise<void>((resolve) => {
    let timer: ReturnType<typeof setTimeout>
    const finish = () => { clearTimeout(timer); signal.removeEventListener('abort', finish); resolve() }
    timer = setTimeout(finish, ms)
    signal.addEventListener('abort', finish, { once: true })
  })
}

export function createLocalAudioAi(signal: AbortSignal, status: (value: FileAnalysisStatus) => void, log?: LogMatch) {
  const current = () => !signal.aborted
  const hydrateSavedCredit = createSavedCreditHydrator(signal)
  const jobId = crypto.randomUUID()
  const complete = new Set<string>()
  const unavailable = new Set<string>()
  let nextPublish = 0

  async function prepare(input: YandexAnalysisInput) {
    const key = audioNameKey(input.artist)
    if (complete.has(key)) { log?.('index', 'ARTIST_INDEX_REUSED'); return true }
    if (unavailable.has(key)) { log?.('index', 'ARTIST_INDEX_UNAVAILABLE'); return false }
    status({ stage: 'artist', name: input.artist })
    if (!await analyzeArtistSteps(input, current, code => log?.('index', code))) {
      if (current()) { unavailable.add(key); log?.('index', 'ARTIST_INDEX_NOT_READY') }
      return false
    }
    complete.add(key)
    log?.('index', 'ARTIST_INDEX_READY')
    return true
  }

  async function resolve(input: YandexAnalysisInput, item: ImportItemInput, album?: string) {
    for (let attempt = 0; attempt < 2 && current(); attempt++) {
      if (!await prepare(input) || !await waitForForegroundPlayback(current)) return undefined
      status({ stage: 'track', name: item.title! })
      const result = await analyzeYandexImport({ ...input, track: {
        title: item.title!, artists: item.artists!, duration_ms: item.duration_ms, ...(album ? { album } : {}),
      } })
      if (!current()) return undefined
      log?.('ai', result.choice ? 'INDEX_CHOICE' : 'INDEX_NO_CHOICE', result.choice ? 1 : 0)
      if (result.partial) log?.('index', 'PARTIAL_INDEX')
      if (!result.needs_analysis) return result
      log?.('index', 'INDEX_REANALYSIS_REQUIRED')
      complete.delete(audioNameKey(input.artist))
    }
  }

  async function materialize(row: ScanRow, candidate: AudioCandidate): Promise<AudioMatch | undefined> {
    const plan = await importMetadataPlan()
    if (!current()) return undefined
    if (!(plan as string[]).includes(candidate.provider ?? '')) { log?.('ai', 'SOURCE_NOT_ENABLED', 1, candidate); return undefined }
    const known = (await readDiscoveryTrackStates([candidate.id]))[candidate.id]
    if (!current()) return undefined
    if (known?.kind === 'ambiguous') { log?.('ai', 'CANONICAL_LINK_AMBIGUOUS', 1, candidate); return undefined }
    let recording = known?.kind === 'known' ? known.recording : undefined
    let linkVerified = !!recording
    if (!recording) {
      await delay(nextPublish - Date.now(), signal)
      if (!current() || !await waitForForegroundPlayback(current)) return undefined
      status({ stage: 'publish', name: candidate.title })
      nextPublish = Date.now() + PUBLISH_INTERVAL
      recording = await importDiscoveryRecording(candidate.id, true)
      if (!current()) return undefined
      // The returned recording may have been merged into a canonical ID
      // from a different provider. Verify the exact discovery link in that case.
      if (recording.metadata?.discovery_id !== candidate.id
        || (row.tags?.album?.trim() && albumTitleKey(recording.metadata?.album_title ?? '') !== albumTitleKey(row.tags.album))) {
        const linked = (await readDiscoveryTrackStates([candidate.id]))[candidate.id]
        if (linked?.kind !== 'known' || linked.recording.id !== recording.id) { log?.('ai', 'CANONICAL_LINK_UNVERIFIED', 1, candidate); return undefined }
        linkVerified = true
      }
    }
    const selection = (record: CatalogTrack): AudioCandidate => ({ ...candidate, id: record.id, kind: 'canonical',
      title: record.title, duration: record.duration_ms, version: record.version_kind,
      artists: record.artists.map(artist => artist.name),
      credit_aliases: record.artists.map(artist => ({ name: artist.name, aliases: artist.alias_names ?? [], canonical_id: artist.id })),
      album: record.metadata?.album_title ?? candidate.album })
    let selected = selection(recording)
    if (!current()) return undefined
    const invalidId = !uuid.test(selected.id)
    const wrongDuration = !compatibleAudioDuration(row, selected) || !candidate.duration || !selected.duration || Math.abs(candidate.duration - selected.duration) > 2500
    const wrongVersion = !sameAudioVersion(candidate, selected)
    // A known canonical redirect cannot erase or substitute guest credits.
    let wrongCredits = (new Set(audioCreditNames(candidate.title, candidate.artists).map(audioNameKey)).size > 1
      || new Set(audioCreditNames(selected.title, selected.artists).map(audioNameKey)).size > 1) && !sameAudioCredits(row, selected)
    const wrongAlbum = !linkVerified && row.tags?.album?.trim() && (!selected.album || albumTitleKey(row.tags.album) !== albumTitleKey(selected.album))
    // Discovery state comes from the device's cached projection. An identity
    // merge can have changed its displayed credits and aliases on the server.
    // Recheck the same exact UUID; never use a different recording or relax
    // the original identity, duration, edition or version safeguards.
    if (wrongCredits && linkVerified && !invalidId && !wrongDuration && !wrongVersion && !wrongAlbum) {
      const page = await readCatalogSearchPage({ kind: 'search', filter: 'recording', query: selected.id }, null, false, signal).catch(() => null)
      if (!current()) return undefined
      const item = page?.items?.length === 1 ? page.items[0] : undefined
      if (!page?.cached && item?.kind === 'recording' && item.recording.id === selected.id) {
        const refreshed = selection(item.recording)
        if (strictAudioMatch(row, refreshed) && sameAudioVersion(candidate, refreshed)
          && refreshed.duration && candidate.duration && Math.abs(refreshed.duration - candidate.duration) <= 2500) {
          selected = refreshed
          wrongCredits = false
          log?.('ai', 'CANONICAL_CREDIT_REFRESH', 1, refreshed)
        }
      }
    }
    if (invalidId || wrongDuration || wrongVersion || wrongCredits || wrongAlbum) {
      if (invalidId) log?.('ai', 'CANONICAL_ID_INVALID', 1, selected)
      if (wrongDuration) log?.('ai', 'CANONICAL_DURATION_MISMATCH', 1, selected)
      if (wrongVersion) log?.('ai', 'CANONICAL_VERSION_MISMATCH', 1, selected)
      if (wrongCredits) log?.('ai', 'CANONICAL_CREDIT_MISMATCH', 1, selected)
      if (wrongAlbum) log?.('ai', 'CANONICAL_ALBUM_MISMATCH', 1, selected)
      return undefined
    }
    log?.('ai', 'CANONICAL_MATCH_VERIFIED', 1, selected)
    return { state: 'unique', candidates: [selected] }
  }

  // A missing/partial artist index is not negative evidence. The ordinary
  // exact tagged release lookup can prove a recording independently. Use the
  // highest-priority enabled source, but never guess between two distinct IDs
  // within that source. The verified provider link survives a renamed album.
  async function confirmFallback(row: ScanRow, candidates: AudioCandidate[]): Promise<AudioMatch | undefined> {
    if (!current() || !row.file || !row.tags?.title || row.issues.includes('duplicate')) return undefined
    try {
      const plan: string[] = await importMetadataPlan()
      if (!current()) return undefined
      const album = row.tags.album?.trim()
      // Hydrate only exact saved-edition suggestions before credit filtering.
      // Sequential requests respect the provider's existing metadata throttle.
      const hydrated: AudioCandidate[] = []
      for (const candidate of candidates) {
        hydrated.push(await hydrateSavedCredit(row, candidate, plan, log))
        if (!current()) return undefined
      }
      logCandidates(log, row, 'fallback', hydrated)
      const valid = hydrated.filter(candidate =>
        (candidate.kind === 'canonical' || candidate.kind === 'discovery' && !!candidate.provider)
        && (!candidate.provider || plan.includes(candidate.provider))
        && (!album || !!candidate.album && albumTitleKey(album) === albumTitleKey(candidate.album))
        && (strictAudioMatch(row, candidate) || !!album && sameAudioCredits(row, candidate) && editionAudioSuggestion(row, candidate)),
      )
      log?.('fallback', 'VALID_CANDIDATES', valid.length, valid[0])
      if (log) {
        const disabled = candidates.filter(candidate => candidate.provider && !plan.includes(candidate.provider))
        if (disabled.length) log('fallback', 'SOURCE_NOT_ENABLED', disabled.length, disabled[0])
      }
      // Prefer a strictly verified existing catalog recording within the
      // matching edition over importing a new provider version. Multiple
      // different catalog IDs are genuinely ambiguous, not a priority tie.
      const existing = valid.filter(candidate => candidate.kind === 'canonical' && candidate.edition && strictAudioMatch(row, candidate))
      const saved = existing.length ? { state: 'none' as const } : savedEquivalentCandidate(valid.filter(candidate => strictAudioMatch(row, candidate)))
      if (saved.state === 'blocked') { log?.('fallback', saved.reason, valid.length); return undefined }
      if (!existing.length && saved.state === 'none' && valid.some(candidate => candidate.edition?.preferredSavedIds?.length || candidate.edition?.savedStateUnavailable)) {
        log?.('fallback', 'SAVED_EQUIVALENT_TRACK_UNVERIFIED', valid.length)
        return undefined
      }
      const rank = (candidate: AudioCandidate) => candidate.provider ? plan.indexOf(candidate.provider) : plan.length
      const best = Math.min(...valid.map(rank))
      const preferred = new Map((existing.length ? existing : saved.state === 'prefer' ? [saved.candidate] : valid.filter(candidate => rank(candidate) === best)).map(candidate => [candidate.id, candidate]))
      log?.('fallback', preferred.size === 1 ? 'UNIQUE_PREFERRED' : preferred.size ? 'AMBIGUOUS_PREFERRED' : 'NO_VALID_CANDIDATE', preferred.size, preferred.values().next().value)
      if (preferred.size !== 1) return undefined
      const candidate = { ...preferred.values().next().value!, evidence: 'discography' as const }
      if (candidate.kind === 'discovery') return await materialize(row, candidate)
      if (!uuid.test(candidate.id)) return undefined
      return { state: 'unique', candidates: [candidate] }
    } catch (reason) {
      log?.('fallback', diagnosticCode(reason))
      return undefined
    }
  }

  return {
    confirmFallback,
    page(page: ScanPage) {
      const items = page.items.flatMap((row, i) => {
        const item = localAudioImportItem(row, page.offset + i)
        return item ? [item] : []
      })
      const byLine = new Map(items.map(item => [item.line_id, item]))
      let preview: Promise<string | undefined> | undefined
      const previewId = () => preview ??= (async () => {
        if (!items.length || !current() || !await waitForForegroundPlayback(current)) return undefined
        const response = await previewImport('local_files', items)
        return response?.preview?.id
      })().catch(() => undefined)

      return async (row: ScanRow, index: number): Promise<AudioMatch | undefined> => {
        const item = byLine.get(`audio-${index}`)
        if (!item || !current() || !navigator.onLine) { log?.('ai', !item ? 'INSUFFICIENT_TAGS' : !navigator.onLine ? 'OFFLINE' : 'CANCELED'); return undefined }
        const id = await previewId()
        if (!id || !current()) { log?.('ai', 'PREVIEW_UNAVAILABLE'); return undefined }
        const album = text(row.tags?.album ?? '', 300)
        for (const artist of item.artists!) {
          if (!current()) return undefined
          try {
            const result = await resolve({ job_id: jobId, preview_id: id, artist }, item, album)
            if (!current()) return undefined
            if (!result?.choice) continue
            const candidate = candidateOf(result.choice)
            logCandidates(log, row, 'ai', [candidate])
            if (!safeFileChoice(row, candidate, Boolean(result.partial), log)) continue
            const matched = await materialize(row, candidate)
            if (matched) return matched
          } catch (reason) {
            log?.('ai', diagnosticCode(reason))
            // The existing local and provider matching remains available on
            // transient errors or when the server is an older version.
          }
        }
        return undefined
      }
    },
  }
}
