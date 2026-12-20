import type { CatalogSearchEntry, ImportItemInput, ScanRow } from '../../../shared/platform'
import type { AudioCandidate, AudioEvidence, AudioMatch } from './localAudioMatching'
import type { ProviderCooldowns } from './missingLookup'
import { readCatalogSearchPage } from '../../../shared/platform'
import { waitForForegroundPlayback } from '../../../shared/platform/playbackPriority'
import { classifyLocalAudio, sufficientAudioTags } from './localAudioMatching'
import { lookupMissingTrack } from './missingLookup'

const mbidPattern = /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i
const isrcPattern = /^[a-z]{2}[a-z0-9]{3}\d{7}$/i
const controls = /\p{Cc}/gu

function catalogCandidate(entry: CatalogSearchEntry, evidence: AudioEvidence): AudioCandidate[] {
  if (entry.kind === 'recording') {
    const record = entry.recording
    return [{
      id: record.id, kind: 'canonical', title: record.title, artists: record.artists.map(artist => artist.name),
      album: record.metadata?.album_title, duration: record.duration_ms, version: record.version_kind, evidence,
    }]
  }
  if (entry.kind === 'catalog_only' && entry.entry.entity === 'recording') {
    const seed = entry.entry
    return [{
      id: seed.external_id, kind: 'snapshot', title: seed.title, artists: seed.artist ? [seed.artist] : [],
      album: seed.album, duration: seed.duration_ms, evidence: 'snapshot',
    }]
  }
  return []
}

export interface LookupContext {
  signal: AbortSignal
  cooldowns: ProviderCooldowns
  borrowExternal: () => boolean
  cache: Map<string, AudioMatch>
}

function queryPart(value: string) {
  return [...value.replaceAll(controls, ' ').trim()].slice(0, 200).join('')
}

export async function matchLocalAudio(row: ScanRow, assets: AudioCandidate[], context: LookupContext): Promise<AudioMatch> {
  const initial = classifyLocalAudio(row, assets)
  if (initial.state !== 'unknown' || !sufficientAudioTags(row)) return initial
  const tags = row.tags!
  const key = JSON.stringify([tags.title, tags.artists, tags.album, tags.duration_ms, tags.mbid, tags.isrc])
  const saved = context.cache.get(key)
  if (saved) return saved
  const title = queryPart(tags.title ?? '')
  if (!title || !await waitForForegroundPlayback(() => !context.signal.aborted)) return { state: 'pending', candidates: [] }
  const candidates: AudioCandidate[] = []
  const offline = !navigator.onLine
  let partial = offline
  const search = async (query: string, evidence: AudioEvidence, localOnly = offline) => {
    if (context.signal.aborted) return
    try {
      const page = await readCatalogSearchPage({ kind: 'search', filter: 'recording', query }, null, localOnly, context.signal)
      if (evidence === 'mbid' && (page.cached || page.device_snapshot)) {
        partial = true
        return
      }
      if (!localOnly && page.cached) partial = true
      if (page.next_cursor != null) partial = true
      candidates.push(...page.items.flatMap(entry => catalogCandidate(entry, evidence)))
    } catch {
      if (!localOnly || offline) partial = true
    }
  }
  if (!offline && tags.mbid && mbidPattern.test(tags.mbid)) {
    await search(`mbid:${tags.mbid.toLowerCase()}`, 'mbid')
    const exact = classifyLocalAudio(row, candidates, partial)
    if (exact.state === 'unique' || exact.state === 'conflict') {
      context.cache.set(key, exact)
      return exact
    }
  }
  if (!offline && tags.isrc && isrcPattern.test(tags.isrc)) await search(tags.isrc.toUpperCase(), 'isrc')
  await search(title, 'catalog', true)
  if (!offline) await search(title, 'catalog', false)
  let outcome = classifyLocalAudio(row, candidates, partial)
  if (outcome.state !== 'ambiguous' && outcome.state !== 'conflict' && !offline && !context.signal.aborted) {
    if (!context.borrowExternal()) return { state: 'pending', candidates: [] }
    const line: ImportItemInput = {
      line_id: 'local-audio-preview', title, artists: tags.artists.map(queryPart).filter(Boolean), duration_ms: tags.duration_ms ?? undefined,
    }
    let external: Awaited<ReturnType<typeof lookupMissingTrack>>
    try {
      external = await lookupMissingTrack(line, tags.album ?? undefined, context.cooldowns, () => !context.signal.aborted)
    } catch {
      return { state: 'pending', candidates: [] }
    }
    candidates.push(...external.choices.map(choice => ({
      kind: choice.kind, id: choice.id, title: choice.title, artists: choice.artists, album: choice.album,
      duration: choice.length, version: choice.versionHint, provider: choice.provider, evidence: 'provider' as const,
    })))
    outcome = classifyLocalAudio(row, candidates, partial || external.partial)
  }
  if (!offline && outcome.state !== 'pending' && !outcome.candidates.some(candidate => candidate.evidence === 'provider'))
    context.cache.set(key, outcome)
  return outcome
}
