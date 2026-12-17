import type { DiscoveryTrack, ExternalTrack, PlaybackSources  } from '../../../shared/platform'
import type { MusicSearchTrace } from './musicSearchTrace'
import { queueSearch } from './searchQueue'

type Alias = NonNullable<DiscoveryTrack['search_aliases']>[number]

const nameSeparators = /[^\p{L}\p{N}]/gu
const versionMarker = /(?:^|[^\p{L}\p{N}])(?:cover|live|remix|karaoke|nightcore|slowed|sped|reverb|demo|acoustic|instrumental|remaster|edit|extended)(?:$|[^\p{L}\p{N}])/iu
const localizedScript = /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Hangul}\p{Script=Cyrillic}\p{Script=Arabic}]/u
const topicSuffix = /\s+[-–—]\s+topic$/i
const singleSuffix = /\s*[-–—]\s*single$/i

function nameKey(title: string) {
  return title.normalize('NFKC').toLowerCase().replace(nameSeparators, '')
}

// A self-titled single adds no release evidence to a track search.
export function isTitleOnlyRelease(title: string, album: string) {
  return nameKey(title) === nameKey(album.replace(singleSuffix, ''))
}

function hasVersion(title: string) {
  return versionMarker.test(title)
}

function localized(left: string, right: string) {
  return localizedScript.test(left) !== localizedScript.test(right)
}

// Align the ordered tracklists. A single missing/extra track can be caused
// by storefront availability. Only accept such an alignment when it is unique
// and at least three quarters of its rows have independently matching titles.
function alignAlbum(reference: readonly DiscoveryTrack[], candidates: readonly ExternalTrack[]): number[] | undefined {
  const difference = candidates.length - reference.length
  if (Math.abs(difference) > 1 || (difference !== 0 && Math.min(reference.length, candidates.length) < 8)) return undefined
  const alignments: number[][] = []
  const slots = difference === 0 ? 1 : Math.max(reference.length, candidates.length)
  for (let gap = 0; gap < slots; gap++) {
    const mapping = reference.map((_, index) => {
      if (difference === 1) return index >= gap ? index + 1 : index
      if (difference === -1) return index === gap ? -1 : index > gap ? index - 1 : index
      return index
    })
    let anchors = 0
    let compatible = true
    for (const [index, row] of reference.entries()) {
      if (mapping[index] === -1) continue
      const candidate = candidates[mapping[index]!]
      if (!candidate || candidate.provider !== 'youtube' || !candidate.duration_ms
        || Math.abs(candidate.duration_ms - row.duration_ms) > 5000) {
        compatible = false
        break
      }
      const name = nameKey(row.title)
      if (name && name === nameKey(candidate.title)) anchors++
    }
    const minimum = difference === 0
      ? Math.max(2, Math.ceil(reference.length / 4))
      : Math.ceil(Math.min(reference.length, candidates.length) * 0.75)
    if (compatible && anchors >= minimum) alignments.push(mapping)
  }
  return alignments.length === 1 ? alignments[0] : undefined
}

// An official album title alone is not evidence. Require a verified alignment
// rather than inferring a translated title from an isolated duration match.
export function matchAlbumPosition(
  selected: DiscoveryTrack,
  reference: readonly DiscoveryTrack[],
  candidates: readonly ExternalTrack[],
): { candidate: ExternalTrack; alias: Alias } | undefined {
  if (reference.length < 3 || reference.length > 100 || candidates.length > 100) return
  const index = reference.findIndex(item => item.id === selected.id)
  if (index < 0 || new Set(reference.map(item => item.id)).size !== reference.length
    || new Set(candidates.map(item => item.external_id)).size !== candidates.length) return
  const mapping = alignAlbum(reference, candidates)
  if (!mapping || mapping[index] === undefined || mapping[index] === -1) return
  const candidate = candidates[mapping[index]!]!
  if (Math.abs((candidate.duration_ms ?? 0) - selected.duration_ms) > 5000) return
  const artist = candidate.channel?.replace(topicSuffix, '').trim()
  if (!artist || Array.from(artist).length > 128 || Array.from(candidate.title).length > 300) return
  const known = [selected.title, ...(selected.search_aliases ?? []).map(alias => alias.title)]
  const exact = known.some(title => nameKey(title) === nameKey(candidate.title))
  if (!exact && (!localized(selected.title, candidate.title) || hasVersion(candidate.title) || hasVersion(selected.title))) return
  return { candidate, alias: { artist, title: candidate.title } }
}

export async function resolveAlbumSource(
  track: DiscoveryTrack,
  accept: (candidate: ExternalTrack, evidence: DiscoveryTrack) => Promise<boolean>,
  isCurrent: () => boolean,
  generation: number | undefined,
  trace: MusicSearchTrace | undefined,
  onCandidates: ((candidates: ExternalTrack[]) => void) | undefined,
  sources: PlaybackSources,
): Promise<boolean> {
  const album = track.album
  if (!album || !isCurrent()) return false
  const names = new Set([album.title, ...(track.search_aliases ?? []).flatMap(alias => alias.album ? [alias.album] : [])])
  let reference: DiscoveryTrack[] | undefined
  for (const name of names) {
    if (!isCurrent()) return false
    if (isTitleOnlyRelease(track.title, name) || track.search_aliases?.some(alias => isTitleOnlyRelease(alias.title, name))) continue
    const query = Array.from(name).slice(0, 200).join('')
    const candidates = await queueSearch('youtube_music_album', query, isCurrent, generation, trace?.track, undefined, sources.searchMusic).catch((error: unknown) => {
      console.warn('[music] official album lookup failed', error)
      return undefined
    })
    if (!isCurrent()) return false
    if (!candidates?.length) continue
    onCandidates?.(candidates)
    // Strict title/artist matching remains sufficient even if album order
    // cannot be verified. The native matcher receives at most 32 rows.
    for (let offset = 0; offset < candidates.length; offset += 32) {
      if (!isCurrent()) return false
      const matches = await sources.matchDiscoveryCandidates(track, candidates.slice(offset, offset + 32)).catch(() => [])
      for (const candidate of matches) {
        if (await accept(candidate, track)) return true
      }
    }
    if (!reference) {
      const result = await sources.discoverCatalog({ scope: 'release', id: album.id, offset: 0 }).catch(() => undefined)
      if (!isCurrent()) return false
      if (!result || result.partial || result.next_offset != null
        || !result.albums?.some(item => item.id === album.id)) {
        if (trace) await trace.report({ stage: 'album_reference_unavailable' })
        return false
      }
      reference = result.tracks
    }
    if (!reference) return false
    const match = matchAlbumPosition(track, reference, candidates)
    if (trace) await trace.report({ stage: 'album_alignment', matched: Boolean(match), reference_count: reference.length, candidate_count: candidates.length })
    if (!match) {
      console.warn('[music] official album track order could not be verified', track.id, { reference: reference.length, candidates: candidates.length })
      continue
    }
    const evidence = { ...track, search_aliases: [match.alias, ...(track.search_aliases ?? [])].slice(0, 6) }
    const matches = await sources.matchDiscoveryCandidates(evidence, [match.candidate]).catch(() => [])
    for (const candidate of matches) {
      if (await accept(candidate, evidence)) return true
    }
  }
  return false
}
