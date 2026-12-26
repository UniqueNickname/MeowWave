import type { CatalogSearchEntry, ImportItemInput, ScanRow } from '../../../shared/platform'
import type { AlbumCache } from './localAudioAlbums'
import type { LogMatch } from './localAudioDiagnostics'
import type { AudioCandidate, AudioEvidence, AudioLookupIssue, AudioMatch } from './localAudioMatching'
import type { ProviderCooldowns } from './missingLookup'
import { readCatalogSearchPage } from '../../../shared/platform'
import { waitForForegroundPlayback } from '../../../shared/platform/playbackPriority'
import { albumAudioCandidates } from './localAudioAlbums'
import { logCandidates } from './localAudioDiagnostics'
import { audioCreditNames, classifyLocalAudio, strictAudioMatch, strictAudioReasons, sufficientAudioTags } from './localAudioMatching'
import { lookupMissingTrack } from './missingLookup'

const mbidPattern = /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i
const isrcPattern = /^[a-z]{2}[a-z0-9]{3}\d{7}$/i
const MAX_CATALOG_PAGES = 3
const controls = /\p{Cc}/gu

function catalogCandidate(entry: CatalogSearchEntry, evidence: AudioEvidence): AudioCandidate[] {
  if (entry.kind === 'recording') {
    const record = entry.recording
    return [{
      id: record.id, kind: 'canonical', title: record.title, artists: record.artists.map(artist => artist.name),
      credit_aliases: record.artists.map(artist => ({ name: artist.name, aliases: artist.alias_names ?? [], canonical_id: artist.id })),
      album: record.metadata?.album_title, duration: record.duration_ms, version: record.version_kind, evidence,
    }]
  }
  return []
}

export interface LookupContext {
  signal: AbortSignal
  cooldowns: ProviderCooldowns
  borrowExternal: () => boolean
  cache: Map<string, AudioMatch>
  albums?: AlbumCache
  log?: LogMatch
  ai?: (row: ScanRow) => Promise<AudioMatch | undefined>
  confirmFallback?: (row: ScanRow, candidates: AudioCandidate[]) => Promise<AudioMatch | undefined>
}

function queryPart(value: string) {
  return [...value.replaceAll(controls, ' ').trim()].slice(0, 200).join('')
}

export async function matchLocalAudio(row: ScanRow, assets: AudioCandidate[], context: LookupContext): Promise<AudioMatch> {
  const log = context.log
  logCandidates(log, row, 'digest', assets)
  const initial = classifyLocalAudio(row, assets)
  log?.('digest', initial.state.toUpperCase(), initial.candidates.length, initial.candidates[0])
  // A managed-file snapshot can predate a proven canonical artist rename.
  // Refresh only an exact recording UUID with a credit-only disagreement;
  // a stale snapshot cannot excuse a different title, duration or version.
  const digest = assets.length === 1 && assets[0]?.evidence === 'digest' ? assets[0] : undefined
  if (initial.state === 'conflict' && digest && mbidPattern.test(digest.id) && navigator.onLine
    && !context.signal.aborted && strictAudioReasons(row, digest).every(reason => reason === 'CREDIT_MISMATCH' || reason === 'ALBUM_KEY_DIFFERENT')) {
    try {
      const page = await readCatalogSearchPage({ kind: 'search', filter: 'recording', query: digest.id }, null, false, context.signal)
      if (context.signal.aborted) return { state: 'pending', candidates: [] }
      if (!page.cached && page.items.length === 1) {
        const refreshed = catalogCandidate(page.items[0]!, 'digest').filter(candidate => candidate.id === digest.id)
        if (refreshed.length === 1 && strictAudioMatch(row, refreshed[0]!) && classifyLocalAudio(row, refreshed).state === 'duplicate') {
          log?.('digest', 'CANONICAL_CREDIT_REFRESH', 1, refreshed[0])
          return { state: 'duplicate', candidates: refreshed }
        }
      }
    } catch { /* Keep the original conflict if current proof is unavailable. */ }
  }
  const hasAlbumTags = !!(row.file && row.tags?.title?.trim() && row.tags.duration_ms && row.tags.album?.trim())
  if (initial.state !== 'unknown' && !(initial.state === 'insufficient' && hasAlbumTags && context.albums)) return initial
  const tags = row.tags!
  const key = JSON.stringify([tags.title, tags.artists, tags.album, tags.duration_ms, tags.mbid, tags.isrc])
  const saved = context.cache.get(key)
  if (saved) { log?.('cache', 'CACHE_HIT', saved.candidates.length, saved.candidates[0]); return saved }
  const title = queryPart(tags.title ?? '')
  if (!title || !await waitForForegroundPlayback(() => !context.signal.aborted)) {
    log?.('catalog', title ? 'PLAYBACK_OR_CANCEL_DEFERRED' : 'EMPTY_TITLE')
    return { state: 'pending', candidates: [] }
  }
  const candidates: AudioCandidate[] = []
  const offline = !navigator.onLine
  let issue: AudioLookupIssue | undefined = offline ? 'offline' : undefined
  if (offline) log?.('catalog', 'OFFLINE')
  const search = async (query: string, evidence: AudioEvidence, localOnly = offline) => {
    let cursor: string | null = null
    const seen = new Set<string | null>()
    do {
      if (context.signal.aborted) return
      try {
        seen.add(cursor)
        const page = await readCatalogSearchPage({ kind: 'search', filter: 'recording', query }, cursor, localOnly, context.signal)
        const fallback = page.cached
        if (!localOnly && fallback) issue ??= 'catalog'
        if (evidence !== 'mbid' || !fallback) {
          const found = page.items.flatMap(entry => catalogCandidate(entry, evidence))
          candidates.push(...found)
          log?.('catalog', fallback ? 'CACHED_PAGE' : evidence === 'mbid' ? 'MBID_PAGE' : evidence === 'isrc' ? 'ISRC_PAGE' : 'TITLE_PAGE', found.length)
        } else log?.('catalog', 'MBID_CACHE_NOT_USED')
        // The optional device cache/snapshot is supplemental. Its cursor must
        // not make a successful server lookup look permanently unfinished.
        if (localOnly || fallback) return
        cursor = page.next_cursor ?? null
      } catch {
        if (!localOnly) issue ??= 'catalog'
        log?.('catalog', localOnly ? 'LOCAL_LOOKUP_FAILED' : 'CATALOG_UNAVAILABLE')
        return
      }
    } while (cursor && seen.size < MAX_CATALOG_PAGES && !seen.has(cursor))
    if (cursor) { issue ??= 'catalog'; log?.('catalog', 'PAGE_LIMIT_OR_INCOMPLETE') }
  }
  if (sufficientAudioTags(row) && !offline && tags.mbid && mbidPattern.test(tags.mbid)) {
    await search(`mbid:${tags.mbid.toLowerCase()}`, 'mbid')
    logCandidates(log, row, 'catalog', candidates)
    const exact = classifyLocalAudio(row, candidates, !!issue)
    if (exact.state === 'unique' || exact.state === 'conflict') {
      log?.('catalog', exact.state === 'unique' ? 'MBID_ACCEPTED' : 'MBID_CONFLICT', exact.candidates.length, exact.candidates[0])
      context.cache.set(key, exact)
      return exact
    }
  }
  // An existing exact album recording or a verified saved edition must be
  // considered before the AI can materialize another provider recording.
  let protectedSavedEdition = false
  const fromAlbum = context.albums && !context.signal.aborted
    ? await albumAudioCandidates(row, context.albums, offline, context.signal, () => { issue ??= 'sources' }, log, () => { protectedSavedEdition = true })
    : []
  if (context.signal.aborted) return { state: 'pending', candidates: [] }
  const anchoredEdition = fromAlbum.some(candidate => candidate.kind === 'canonical' && strictAudioMatch(row, candidate)
    || candidate.edition?.preferredSavedIds?.length || candidate.edition?.savedStateUnavailable)
  const reviewAlbum = async (): Promise<AudioMatch> => {
    const confirmed = await context.confirmFallback?.(row, fromAlbum)
    log?.('album', confirmed ? 'ALBUM_MATCH_ACCEPTED' : 'ALBUM_SUGGESTIONS_REMAIN', fromAlbum.length, confirmed?.candidates[0] ?? fromAlbum[0])
    return confirmed ?? { state: 'ambiguous', candidates: fromAlbum }
  }
  if (anchoredEdition) return reviewAlbum()
  if (protectedSavedEdition) {
    log?.('album', 'SAVED_EQUIVALENT_TRACK_UNVERIFIED', fromAlbum.length)
    return fromAlbum.length ? { state: 'ambiguous', candidates: fromAlbum } : { state: 'pending', candidates: [], issue: issue ?? 'sources' }
  }
  if (context.ai && sufficientAudioTags(row) && !offline && !context.signal.aborted) {
    log?.('ai', 'AI_LOOKUP_STARTED')
    const choice = await context.ai(row)
    if (context.signal.aborted) return { state: 'pending', candidates: [] }
    if (choice) {
      log?.('ai', 'AI_MATCH_ACCEPTED', choice.candidates.length, choice.candidates[0])
      context.cache.set(key, choice)
      return choice
    }
    log?.('ai', 'NO_ACCEPTED_AI_CHOICE')
  }
  if (fromAlbum.length && !context.signal.aborted) return reviewAlbum()
  if (initial.state === 'insufficient') return issue ? { state: 'pending', candidates: [], issue } : initial
  if (!offline && tags.isrc && isrcPattern.test(tags.isrc)) await search(tags.isrc.toUpperCase(), 'isrc')
  if (!offline) await search(title, 'catalog', false)
  await search(title, 'catalog', true)
  logCandidates(log, row, 'catalog', candidates)
  let outcome = classifyLocalAudio(row, candidates, !!issue)
  if (outcome.state !== 'ambiguous' && outcome.state !== 'conflict' && !offline && !context.signal.aborted) {
    if (!context.borrowExternal()) {
      log?.('provider', 'LOOKUP_BUDGET_EXHAUSTED')
      return { state: 'pending', candidates: [], issue: issue ?? 'deferred' }
    }
    const line: ImportItemInput = {
      line_id: 'local-audio-preview', title, artists: audioCreditNames(title, tags.artists).map(queryPart).filter(Boolean), duration_ms: tags.duration_ms ?? undefined,
    }
    let external: Awaited<ReturnType<typeof lookupMissingTrack>>
    try {
      external = await lookupMissingTrack(line, tags.album ?? undefined, context.cooldowns, () => !context.signal.aborted)
    } catch {
      log?.('provider', 'LOOKUP_FAILED')
      return { state: 'pending', candidates: [], issue: issue ?? 'sources' }
    }
    const externalCandidates: AudioCandidate[] = external.choices.map(choice => ({
      kind: choice.kind, id: choice.id, title: choice.title, artists: choice.artists, album: choice.album,
      duration: choice.length, version: choice.versionHint, provider: choice.provider, evidence: 'provider' as const,
    }))
    candidates.push(...externalCandidates)
    logCandidates(log, row, 'provider', externalCandidates)
    if (external.partial) { issue ??= 'sources'; log?.('provider', 'PARTIAL_RESPONSE') }
    if (!external.answered) log?.('provider', 'NO_PROVIDER_ANSWERED')
    else if (!externalCandidates.length) log?.('provider', 'ANSWERED_NO_CANDIDATES')
    outcome = classifyLocalAudio(row, candidates, !!issue)
    // A completed lookup with an empty result isn't the same as no answer.
    // Keep the warning/retry separately; never let it mask usable candidates.
    if (outcome.state === 'pending' && issue && external.answered)
      return { state: 'unknown', candidates: [], issue }
  }
  if (outcome.state === 'ambiguous' && !context.signal.aborted && context.confirmFallback) {
    const confirmed = await context.confirmFallback(row, outcome.candidates)
    if (confirmed) { outcome = confirmed; log?.('fallback', 'FALLBACK_ACCEPTED', confirmed.candidates.length, confirmed.candidates[0]) }
  }
  if (!offline && outcome.state !== 'pending' && !outcome.candidates.some(candidate => candidate.evidence === 'provider'))
    context.cache.set(key, outcome)
  return outcome.state === 'pending' && issue ? { ...outcome, issue } : outcome
}
