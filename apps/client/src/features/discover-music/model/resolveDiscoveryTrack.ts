import type { DiscoveryTrack, ExternalTrack, MusicSearchProvider, PlaybackSources } from '../../../shared/platform'
import type { MusicTraceTrack } from '../../../shared/platform/music'
import type { MusicSearchTrace } from './musicSearchTrace'
import { nativePlaybackSources } from '../../../shared/platform'
import { createMusicSearchTrace, traceErrorCode } from './musicSearchTrace'
import { isTitleOnlyRelease, resolveAlbumSource } from './resolveAlbumSource'
import { queueSearch } from './searchQueue'

const localizedScript = /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Hangul}\p{Script=Cyrillic}\p{Script=Arabic}]/u
const quoteCharacters = /["\r\n]/g

const queryWhitespace = /\s+/g
const neteaseTrackId = /^ne-t-([1-9]\d{0,19})$/

function queryKey(value: string) {
  return value.normalize('NFKC').trim().toLowerCase().replace(queryWhitespace, ' ')
}

export const automaticProviders: MusicSearchProvider[] = ['soundcloud', 'hitmos_fm', 'youtube_music', 'youtube']

export function sourceOf(surface: MusicSearchProvider) {
  return surface === 'youtube_music' || surface === 'youtube_music_album' ? 'youtube' : surface
}

// Metadata is not an audio descriptor. Search only for the selected recording,
// then try compatible full-audio candidates in priority order.
export async function resolveDiscoveryTrack(
  track: DiscoveryTrack,
  accept: (candidate: ExternalTrack, traceTrack?: MusicTraceTrack) => Promise<boolean>,
  isCurrent: () => boolean,
  generation?: number,
  onSearch?: () => void,
  onCandidates?: (evidence: DiscoveryTrack, candidates: ExternalTrack[]) => Promise<void>,
  acceptPreview?: (candidate: ExternalTrack) => Promise<boolean>,
  sources: PlaybackSources = nativePlaybackSources,
  policy?: {
    providers: readonly MusicSearchProvider[]
    allows: (provider: ExternalTrack['provider']) => boolean
  },
): Promise<boolean> {
  const query = Array.from(`${track.artist.name} ${track.title}`).slice(0, 200).join('')
  const seen = new Set<string>()
  const searched = new Set<string>()
  let trace: MusicSearchTrace | undefined
  let authenticationRequired = false
  const previewPool: ExternalTrack[] = []
  let previewEvidence = track
  function collectPreview(candidates: ExternalTrack[]) {
    if (acceptPreview) previewPool.push(...candidates.filter(candidate => !policy || policy.allows(candidate.provider)))
  }
  async function tryPreviews() {
    if (!acceptPreview || !isCurrent()) return false
    const available = previewPool.filter(candidate => !seen.has(`${candidate.provider}:${candidate.external_id}`))
    let ranked: ExternalTrack[] = []
    // Merge small batches through the same native ranking; IPC accepts 32 rows.
    for (let offset = 0; offset < available.length; offset += 24) {
      if (!isCurrent()) return false
      const matches = await sources.matchDiscoveryCandidates(previewEvidence, [...ranked, ...available.slice(offset, offset + 24)], true).catch(() => ranked)
      const unique = new Map<string, ExternalTrack>()
      for (const candidate of matches) {
        const key = `${candidate.provider}:${candidate.external_id}`
        if (!unique.has(key)) unique.set(key, candidate)
      }
      ranked = [...unique.values()].slice(0, 8)
    }
    for (const candidate of ranked.slice(0, 3)) {
      if (!isCurrent()) return false
      if (await acceptPreview(candidate).catch(() => false)) return isCurrent()
    }
    return false
  }
  async function tryCandidate(candidate: ExternalTrack, evidence = track) {
    if (!isCurrent() || policy && !policy.allows(candidate.provider)) return false
    const key = `${candidate.provider}:${candidate.external_id}`
    const source = { provider: candidate.provider, external_id: candidate.external_id }
    if (seen.has(key)) {
      if (trace) await trace.report({ stage: 'duplicate_candidate', ...source })
      return false
    }
    seen.add(key)
    if (trace) await trace.report({ stage: 'candidate_attempt', ...source })
    let errorCode: string | undefined
    const accepted = await (trace ? accept(candidate, trace.track) : accept(candidate)).catch((error: unknown) => {
      console.warn('[music] candidate rejected', candidate.provider, candidate.external_id, error)
      errorCode = traceErrorCode(error)
      authenticationRequired ||= errorCode === 'PROVIDER_AUTHENTICATION_REQUIRED' || errorCode === 'EXTERNAL_PROVIDER_AUTHENTICATION_REQUIRED'
      return false
    })
    if (trace) await trace.report({ stage: 'candidate_outcome', ...source, accepted, error_code: errorCode ?? (accepted ? undefined : 'CANDIDATE_NOT_ACCEPTED') })
    if (!accepted) return false
    if (isCurrent()) await sources.rememberDiscoverySource(evidence, candidate).catch((error: unknown) => {
      console.warn('[music] could not persist resolved source', track.id, error)
    })
    return isCurrent()
  }

  const hint = await sources.readDiscoverySource(track).catch((error: unknown) => {
    console.warn('[music] source hint unavailable', error)
    return null
  })
  trace = await createMusicSearchTrace(track, sources)
  if (trace) {
    await trace.report({ stage: 'started' })
    await trace.report({ stage: 'hint', found: Boolean(hint) })
  }
  async function resolve() {
    // Native hint reads validate identity using the same Rust matcher.
    if (hint && await tryCandidate(hint)) return true
    if (!isCurrent()) return false
    onSearch?.()
    const result = await sources.discoverCatalog({ scope: 'recording_aliases', id: track.id, offset: 0 }).catch(() => undefined)
    if (!isCurrent()) return false
    const exact = result?.tracks?.find(item => item.id === track.id)
    const aliases = exact && Math.abs(exact.duration_ms - track.duration_ms) <= 5000
      ? (exact.search_aliases ?? []).slice(0, 6)
      : []
    const evidence = aliases.length ? { ...track, search_aliases: aliases } : track
    previewEvidence = evidence
    if (trace) await trace.report({ stage: 'aliases', count: aliases.length })
    if (aliases.length) {
      const alternateHint = await sources.readDiscoverySource(evidence).catch(() => null)
      if (alternateHint && await tryCandidate(alternateHint, evidence)) return true
    }
    if (policy?.providers.length === 0) return false
    const expectedTitles = [...new Set([track.title, ...aliases.map(alias => alias.title)])]
    const observed = new Set<string>()
    async function search(provider: MusicSearchProvider, query: string, target = evidence) {
      if (!isCurrent() || policy && !policy.allows(sourceOf(provider))) return false
      const key = `${provider}:${queryKey(query)}`
      if (searched.has(key)) return false
      searched.add(key)
      onSearch?.()
      const candidates = await queueSearch(provider, query, isCurrent, generation, trace?.track, expectedTitles, sources.searchMusic).catch((error: unknown) => {
        console.warn('[music] provider search failed', provider, error)
        authenticationRequired ||= traceErrorCode(error) === 'PROVIDER_AUTHENTICATION_REQUIRED'
        return undefined
      })
      if (!isCurrent()) return false
      if (!candidates) return false
      const fresh = candidates.filter(candidate => {
        const key = JSON.stringify([candidate.provider, candidate.external_id, candidate.title, candidate.channel, candidate.artists, candidate.duration_ms])
        if (observed.has(key)) return false
        observed.add(key)
        return true
      })
      const allowed = policy ? fresh.filter(candidate => policy.allows(candidate.provider)) : fresh
      collectPreview(allowed)
      await onCandidates?.(target, allowed)
      if (!isCurrent()) return false
      const matches: ExternalTrack[] = []
      // Soulseek may return many filenames. Keep the adapter's quality order
      // across bounded native identity-verification batches.
      for (let offset = 0; offset < allowed.length; offset += 32) {
        if (!isCurrent()) return false
        matches.push(...await sources.matchDiscoveryCandidates(target, allowed.slice(offset, offset + 32)).catch((error: unknown) => {
          console.warn('[music] native candidate matching failed', error)
          return []
        }))
      }
      for (const candidate of matches) {
        if (!isCurrent()) return false
        if (await tryCandidate(candidate, target)) {
          await sources.reportMusicResolution(provider, candidates.length, matches.length, true).catch(() => {})
          return true
        }
      }
      await sources.reportMusicResolution(provider, candidates.length, matches.length, false).catch(() => {})
      return false
    }

    for (const provider of policy?.providers ?? automaticProviders) {
      if (!isCurrent()) return false
      // A namespaced metadata row carries the exact audio provider ID;
      // still pass it through policy, availability and native matching.
      const exact = provider === 'netease'
        ? neteaseTrackId.exec(track.id)?.[1]
        : undefined
      if (await search(provider, exact ?? query)) return true
    }
    // A short title can be drowned out by unrelated artist/channel results.
    // Keep the artist and album in the focused query; native matching is unchanged.
    const quoted = `"${track.title.replace(quoteCharacters, '')}"`
    if (isCurrent()) {
      const focused = Array.from(`${track.artist.name} ${quoted}`).slice(0, 200).join('')
      if (await search('youtube', focused)) return true
      const video = `${Array.from(focused).slice(0, 197).join('')} MV`
      if (await search('youtube', video)) return true
    }
    if (track.album?.title && !isTitleOnlyRelease(track.title, track.album.title) && isCurrent()) {
      const focused = Array.from(`${track.artist.name} ${quoted} ${track.album.title}`).slice(0, 200).join('')
      if (await search('youtube', focused)) return true
      const releaseQuery = Array.from(`${track.title} ${track.album.title}`).slice(0, 200).join('')
      if (releaseQuery !== query && await search('youtube', releaseQuery)) return true
    }
    if (!aliases.length) return (!policy || policy.allows('youtube')) && resolveAlbumSource(track, tryCandidate, isCurrent, generation, trace, collectPreview, sources)

    // Keep the display title, source identity and duration unchanged. Try the
    // verified alternate titles first on international music/video providers.
    const queries = new Set<string>([queryKey(query)])
    // A short translated title is easily drowned out by unrelated artist hits.
    // Search for the complete localized title before spending more requests
    // on the general providers; matching still requires verified metadata.
    const localizedTitles = new Set(aliases
      .filter(alias => queryKey(alias.title) !== queryKey(track.title) && localizedScript.test(alias.title))
      .map(alias => alias.title))
    for (const title of localizedTitles) {
      const quoted = `"${title.replace(quoteCharacters, '')}"`
      const album = aliases.find(alias => alias.title === title && alias.album)?.album
      for (const term of [`${quoted} ${track.artist.name}`, quoted, ...(album ? [`${quoted} ${album}`] : [])]) {
        const alternate = Array.from(term).slice(0, 200).join('')
        if (queries.has(queryKey(alternate))) continue
        queries.add(queryKey(alternate))
        if (!isCurrent()) return false
        if (await search('youtube', alternate, evidence)) return true
      }
    }
    for (const alias of aliases) {
      for (const name of [alias.artist, track.artist.name]) {
        const alternate = Array.from(`${name} ${alias.title}`).slice(0, 200).join('')
        if (queries.has(queryKey(alternate))) continue
        queries.add(queryKey(alternate))
        for (const provider of policy?.providers ?? automaticProviders) {
          if (!isCurrent()) return false
          if (await search(provider, alternate, evidence)) return true
        }
      }
      const album = alias.album ?? track.album?.title
      if (album && !isTitleOnlyRelease(alias.title, album)) {
        const alternate = Array.from(`${alias.title} ${album}`).slice(0, 200).join('')
        if (!queries.has(queryKey(alternate))) {
          queries.add(queryKey(alternate))
          if (await search('youtube', alternate, evidence)) return true
        }
      }
    }
    if ((!policy || policy.allows('youtube')) && await resolveAlbumSource(evidence, tryCandidate, isCurrent, generation, trace, collectPreview, sources)) return true
    console.warn('[music] all alternate searches exhausted', track.id)
    return false
  }
  let accepted = false
  try {
    accepted = await resolve()
    if (!accepted && isCurrent()) accepted = await tryPreviews()
    if (!accepted && isCurrent() && authenticationRequired) throw new Error('EXTERNAL_PROVIDER_AUTHENTICATION_REQUIRED')
    return accepted
  } finally {
    if (trace) await trace.report({ stage: 'finished', accepted, canceled: !isCurrent() })
  }
}
