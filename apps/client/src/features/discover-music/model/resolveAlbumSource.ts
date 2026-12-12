import type { DiscoveryTrack, ExternalTrack } from '../../../shared/platform'
import { discoverCatalog, matchDiscoveryCandidates } from '../../../shared/platform/discovery'
import { queueSearch } from './searchQueue'

type Alias = NonNullable<DiscoveryTrack['search_aliases']>[number]

const nameSeparators = /[^\p{L}\p{N}]/gu
const versionMarker = /(?:^|[^\p{L}\p{N}])(?:cover|live|remix|karaoke|nightcore|slowed|sped|reverb|demo|acoustic|instrumental|remaster|edit|extended)(?:$|[^\p{L}\p{N}])/iu
const localizedScript = /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Hangul}\p{Script=Cyrillic}\p{Script=Arabic}]/u
const topicSuffix = /\s+[-–—]\s+topic$/i

function nameKey(title: string) {
  return title.normalize('NFKC').toLowerCase().replace(nameSeparators, '')
}

function hasVersion(title: string) {
  return versionMarker.test(title)
}

function localized(left: string, right: string) {
  return localizedScript.test(left) !== localizedScript.test(right)
}

// An official album title is not sufficient by itself. Require the complete
// ordered tracklist, compatible durations and independent matching titles.
// Never infer a different-language title from an isolated duration match.
export function matchAlbumPosition(
  selected: DiscoveryTrack,
  reference: readonly DiscoveryTrack[],
  candidates: readonly ExternalTrack[],
): { candidate: ExternalTrack; alias: Alias } | undefined {
  if (reference.length < 3 || reference.length > 100 || candidates.length !== reference.length) return
  const index = reference.findIndex(item => item.id === selected.id)
  if (index < 0 || new Set(reference.map(item => item.id)).size !== reference.length
    || new Set(candidates.map(item => item.external_id)).size !== candidates.length) return
  let anchors = 0
  for (const [position, row] of reference.entries()) {
    const candidate = candidates[position]
    if (!candidate || candidate.provider !== 'youtube' || !candidate.duration_ms
      || Math.abs(candidate.duration_ms - row.duration_ms) > 5000) return
    const name = nameKey(row.title)
    if (name && name === nameKey(candidate.title)) anchors++
  }
  if (anchors < Math.max(2, Math.ceil(reference.length / 4))) return
  const candidate = candidates[index]!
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
  generation?: number,
): Promise<boolean> {
  const album = track.album
  if (!album || !isCurrent()) return false
  const names = new Set([album.title, ...(track.search_aliases ?? []).flatMap(alias => alias.album ? [alias.album] : [])])
  let reference: DiscoveryTrack[] | undefined
  for (const name of names) {
    if (!isCurrent()) return false
    const query = Array.from(name).slice(0, 200).join('')
    const candidates = await queueSearch('youtube_music_album', query, isCurrent, generation).catch((error: unknown) => {
      console.warn('[music] official album lookup failed', error)
      return undefined
    })
    if (!isCurrent()) return false
    if (!candidates?.length) continue
    // Strict title/artist matching remains sufficient even if album order
    // cannot be verified. The native matcher receives at most 32 rows.
    for (let offset = 0; offset < candidates.length; offset += 32) {
      if (!isCurrent()) return false
      const matches = await matchDiscoveryCandidates(track, candidates.slice(offset, offset + 32)).catch(() => [])
      for (const candidate of matches) {
        if (await accept(candidate, track)) return true
      }
    }
    if (!reference) {
      const result = await discoverCatalog({ scope: 'release', id: album.id, offset: 0 }).catch(() => undefined)
      if (!isCurrent()) return false
      if (!result || result.partial || result.next_offset != null
        || !result.albums?.some(item => item.id === album.id)) return false
      reference = result.tracks
    }
    if (!reference) return false
    const match = matchAlbumPosition(track, reference, candidates)
    if (!match) {
      console.warn('[music] official album track order could not be verified', track.id)
      continue
    }
    const evidence = { ...track, search_aliases: [match.alias, ...(track.search_aliases ?? [])].slice(0, 6) }
    const matches = await matchDiscoveryCandidates(evidence, [match.candidate]).catch(() => [])
    for (const candidate of matches) {
      if (await accept(candidate, evidence)) return true
    }
  }
  return false
}
