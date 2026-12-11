import type { CatalogTrack, DiscoveryTrack, ExternalTrack } from '../../../shared/platform'

const cyrillicYo = /ё/g
const punctuation = /[^\p{L}\p{N}]+/gu
const topicSuffix = /\s+[-–—]\s+Topic$/i
const vevoSuffix = /vevo$/i
const benignSuffix = /\s*[[(](?:album version|original mix|soundtrack version|official music video|music video|official video|official audio|lyric video|lyrics|official visualizer|visualizer|m\/v|mv)[\])]\s*$/i
const compactPunctuation = /['’./\\]/g
const packagingSuffix = /\s*[[(](?:official (?:music )?video|official audio|lyric video|lyrics|official visualizer)[\])]\s*$/i
const separator = /\s+[-–—]\s+/

// This is a conservative presentation-only equivalence, not a catalog merge.
// Version markers remain part of the title; duration must be known on both sides.
function normalize(value: string) {
  return value.normalize('NFKC').toLowerCase().replace(cyrillicYo, 'е').replace(punctuation, ' ').trim()
}

function identity(track: ExternalTrack) {
  let title = track.title.trim()
  let artist = track.channel?.trim().replace(topicSuffix, '') ?? ''
  if (track.provider === 'youtube') {
    // Official video/lyric packaging does not identify a different recording.
    title = title.replace(packagingSuffix, '')
    const parts = title.split(separator)
    if (parts.length === 2 && parts[0] && parts[1]) {
      artist = parts[0]
      title = parts[1]
    }
  }
  return { artist: normalize(artist), title: normalize(title), duration: track.duration_ms }
}

export function sameRecording(left: ExternalTrack, right: ExternalTrack) {
  const a = identity(left)
  const b = identity(right)
  return Boolean(a.artist && a.title && a.artist === b.artist && a.title === b.title
    && a.duration && b.duration && Math.abs(a.duration - b.duration) <= 5000)
}

export function exactRecordingQuery(query: string, track: ExternalTrack) {
  const { artist, title, duration } = identity(track)
  const key = normalize(query)
  return Boolean(artist && title && duration && (key === `${artist} ${title}` || key === `${title} ${artist}`))
}

export function explicitRecordingQuery(query: string) {
  return separator.test(query)
}

// Apply the extra aliases only when resolving a selected catalog track, not
// when deduplicating general search results or merging catalog identities.
function comparable(value: string) {
  return normalize(value.normalize('NFKC').replace(compactPunctuation, ''))
}

function displayTitle(value: string) {
  let title = value.trim()
  let previous: string
  do {
    previous = title
    title = title.replace(benignSuffix, '').trim()
  } while (title !== previous)
  return title
}

export function matchesDiscoveryTrack(target: DiscoveryTrack, candidate: ExternalTrack) {
  if (!candidate.duration_ms || Math.abs(candidate.duration_ms - target.duration_ms) > 5000) return false
  const match = identity(candidate)
  if (match.artist === normalize(target.artist.name) && match.title === normalize(target.title)) return true
  const title = displayTitle(candidate.title)
  const artist = candidate.channel?.trim().replace(topicSuffix, '') ?? ''
  const targetArtist = comparable(target.artist.name)
  const targetTitle = comparable(displayTitle(target.title))
  if (!targetArtist || !targetTitle) return false
  const channelMatches = comparable(artist) === targetArtist
    || (candidate.provider === 'youtube' && vevoSuffix.test(artist)
      && comparable(artist.replace(vevoSuffix, '')).replaceAll(' ', '') === targetArtist.replaceAll(' ', ''))
  if (channelMatches && comparable(title) === targetTitle) return true
  if (candidate.provider === 'youtube' || candidate.provider === 'soundcloud') {
    const parts = title.split(separator)
    if (parts.length === 2 && parts[0] && parts[1]) {
      return comparable(parts[0]) === targetArtist && comparable(parts[1]) === targetTitle
    }
  }
  return false
}

export function matchesLocalRecording(target: DiscoveryTrack, recording: CatalogTrack) {
  // Do not collapse versions that are explicitly marked in the local catalog
  // but have no corresponding version in the external title.
  if (!['original', 'unknown'].includes(recording.version_kind)
    && !normalize(target.title).split(' ').includes(normalize(recording.version_kind))) return false
  return Boolean(recording.duration_ms && Math.abs(recording.duration_ms - target.duration_ms) <= 5000
    && normalize(recording.title) === normalize(target.title)
    && recording.artists.some(artist => normalize(artist.name) === normalize(target.artist.name)))
}
