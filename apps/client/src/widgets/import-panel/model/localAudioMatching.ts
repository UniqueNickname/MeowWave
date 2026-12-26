import type { ScanRow } from '../../../shared/platform'
import type { AudioAlbum } from './localAudioAlbums'

export type AudioEvidence = 'digest' | 'mbid' | 'isrc' | 'catalog' | 'provider' | 'discography'
export type AudioMatchState = 'unique' | 'ambiguous' | 'unknown' | 'duplicate' | 'conflict' | 'insufficient' | 'pending'
export interface AudioCandidate {
  id: string
  kind: 'canonical' | 'discovery' | 'release'
  title: string
  artists: string[]
  duration?: number | null
  version?: string
  album?: string | null
  evidence: AudioEvidence
  provider?: string
  edition?: AudioAlbum
  aliases?: { title: string; artist: string; album?: string }[]
  credit_aliases?: { name: string; aliases: string[]; canonical_id?: string }[]
}
export type AudioLookupIssue = 'offline' | 'catalog' | 'sources' | 'deferred'
export interface AudioMatch { state: AudioMatchState; candidates: AudioCandidate[]; issue?: AudioLookupIssue }

export function needsAudioLookup(match: AudioMatch | undefined) {
  return !match || match.state === 'pending' || (match.state === 'unknown' && !!match.issue)
}

const whitespace = /\s+/g
const creditSeparator = /[,;]\s+/u
const featureCreditSeparator = /[,;]\s+|\s+(?:feat(?:uring)?\.?|ft\.?)\s+/iu
const featureSuffix = /\s*[([]\s*(?:feat(?:uring)?\.?|ft\.?)\s+([^\s\])][^\])]*)[\])]\s*$/iu
const bilingualSeparator = /\s+[|/]\s+/
const versionRules: Array<[string, RegExp]> = [
  ['live', /\b(?:live|concert)\b|концерт|ライブ/u],
  ['remix', /\b(?:remix|bootleg)\b|ремикс|リミックス/u],
  ['acoustic', /\b(?:acoustic|unplugged)\b|акустич/u],
  ['cover', /\bcover\b|кавер|カバー|歌ってみた/u],
  ['instrumental', /\b(?:instrumental|off vocal|karaoke)\b|инструментал|караоке|オフボーカル/u],
  ['remaster', /\bremaster(?:ed)?\b|ремастер/u],
  ['edit', /\b(?:edit|extended|tv size)\b/u],
  ['demo', /\bdemo\b|демо/u],
  ['speed', /\b(?:sped up|slowed|nightcore)\b/u],
  ['clean', /\b(?:clean|censored)\b/u],
]

export function audioNameKey(text: string) {
  return text.normalize('NFKC').trim().toLowerCase().replace(whitespace, ' ')
}

// Normalize presentation, not editions: never remove "Deluxe", "Live",
// translations or arbitrary parentheticals from an album's identity.
const soundtrackSuffix = /[:\s([—–-]+(?:original soundtrack|original sound track|original game soundtrack|ost)[\s)\]]*$/iu

export function soundtrackBase(title: string) {
  return title.normalize('NFKC').trim().replace(soundtrackSuffix, '').trim()
}

const singleQuotes = /[‘’]/gu
const doubleQuotes = /[“”]/gu

export function albumTitleKey(title: string) {
  return audioNameKey(soundtrackBase(title)).replace(singleQuotes, "'").replace(doubleQuotes, '"')
}

function artistKeys(names: ReadonlyArray<string>) {
  return new Set(names.flatMap(name => [name, ...name.split(creditSeparator)]).map(audioNameKey).filter(Boolean))
}

// A complete rendition still needs a compatible duration and version even
// when an album credit or a provider-declared title alias supplies evidence.
export function editionAudioSuggestion(row: ScanRow, candidate: AudioCandidate) {
  const tags = row.tags
  if (!row.file || !tags?.title || !tags.album || !candidate.edition || !compatibleAudioDuration(row, candidate)) return false
  if (albumTitleKey(tags.album) !== albumTitleKey(candidate.edition.title)
    || versions(tags.title) !== versions(candidate.title, candidate.version)) return false
  const trackCredits = artistKeys([...tags.artists, ...tags.composers])
  const albumCredits = artistKeys(tags.album_artists)
  const relatedRelease = !!candidate.edition.artist && [...artistKeys([candidate.edition.artist])].some(name => albumCredits.has(name))
  const relatedTrack = sameAudioCredits(row, candidate) || [...artistKeys(candidate.artists)].some(name => trackCredits.has(name) || albumCredits.has(name))
  if ((sameTitle(tags.title, candidate.title) || sameTitle(withoutFeature(tags.title), withoutFeature(candidate.title))) && (relatedTrack || relatedRelease)) return true
  return !!candidate.aliases?.some(alias => (!alias.album || albumTitleKey(alias.album) === albumTitleKey(tags.album!))
    && sameTitle(tags.title!, alias.title)
    && (trackCredits.has(audioNameKey(alias.artist)) || albumCredits.has(audioNameKey(alias.artist))))
}

// Providers can put a featuring credit in a separate ARTIST tag, in a
// joined credit, or in the title. Normalize only explicit credit separators;
// never drop a credited artist to make a solo and collaboration match.
function withoutFeature(title: string) {
  return title.replace(featureSuffix, '').trim()
}

export function audioCreditNames(title: string, names: string[]) {
  const featured = title.match(featureSuffix)?.[1]
  return [...names, ...(featured ? [featured] : [])].flatMap(name => name.split(featureCreditSeparator))
    .map(name => name.trim()).filter(Boolean)
}

export function sameAudioCredits(row: ScanRow, candidate: Pick<AudioCandidate, 'title' | 'artists' | 'credit_aliases'>) {
  const tags = row.tags
  return !!tags?.title && sameCreditNames(tags.title, tags.artists, candidate)
}

export function sameCreditNames(title: string, artists: string[], candidate: Pick<AudioCandidate, 'title' | 'artists' | 'credit_aliases'>) {
  const left = audioCreditNames(title, artists)
  const right = audioCreditNames(candidate.title, candidate.artists)
  if (credit(left) && credit(left) === credit(right)) return true
  // Each known alias belongs to a credited canonical artist, not a global
  // translation table. Never substitute a guest or guess an ambiguous alias.
  const proven = new Map<string, { canonicalId?: string; aliases: Set<string> }>()
  for (const artist of candidate.credit_aliases ?? []) {
    const name = audioNameKey(artist.name)
    if (!name || !right.some(value => audioNameKey(value) === name)) continue
    const canonicalId = artist.canonical_id
    const prior = proven.get(name)
    // Duplicate labels are safe only if they reference the same exact
    // canonical identity. Never merge names based on overlapping aliases.
    if (prior && (!canonicalId || prior.canonicalId !== canonicalId)) return false
    const aliases = prior?.aliases ?? new Set<string>()
    for (const alias of artist.aliases.map(audioNameKey).filter(Boolean)) aliases.add(alias)
    proven.set(name, { canonicalId, aliases })
  }
  if (!proven.size) return false
  const groups = new Map<string, Set<string>>()
  for (const name of new Set(right.map(audioNameKey).filter(Boolean))) {
    const evidence = proven.get(name)
    const group = evidence?.canonicalId ? `id:${evidence.canonicalId}` : `name:${name}`
    const aliases = groups.get(group) ?? new Set<string>()
    aliases.add(name)
    for (const alias of evidence?.aliases ?? []) aliases.add(alias)
    groups.set(group, aliases)
  }
  const local = new Set(left.map(audioNameKey).filter(Boolean))
  if (!local.size || local.size !== groups.size) return false
  const assigned = new Set<string>()
  for (const key of local) {
    const owners = [...groups].filter(([, aliases]) => aliases.has(key)).map(([id]) => id)
    if (owners.length !== 1 || assigned.has(owners[0]!)) return false
    assigned.add(owners[0]!)
  }
  return assigned.size === groups.size
}

function credit(values: string[]) {
  const keys = new Set(values.map(audioNameKey).filter(Boolean))
  return [...keys].sort().join('\u001F')
}

// Preserve the complete version label, normalizing only typography and the
// abbreviation used by catalogs for a version qualifier. A base recording
// must not match a differently named version just because the suffix is short.
const titleDashes = /\s*[-–—]\s*/gu
const versionQualifier = /(?:\bversion|\bver\.?|\binstrumental)$/u
const versionAbbreviation = /\bver\.?$/u

export function trackTitleKey(title: string) {
  const key = audioNameKey(title).replace(singleQuotes, "'").replace(doubleQuotes, '"').replace(titleDashes, ' - ').trim()
  let base = key
  let qualifier = ''
  if (key.endsWith(')') || key.endsWith(']')) {
    const open = key.lastIndexOf(key.endsWith(')') ? '(' : '[')
    if (open > 0) {
      base = key.slice(0, open).trim()
      qualifier = key.slice(open + 1, -1).trim()
    }
  } else {
    const ending = key.endsWith(' -') ? key.slice(0, -2).trimEnd() : key
    const dash = ending.lastIndexOf(' - ')
    if (dash > 0) {
      base = ending.slice(0, dash).trim()
      qualifier = ending.slice(dash + 3).trim()
    }
  }
  if (qualifier && versionQualifier.test(qualifier) && !['(', ')', '[', ']'].some(bracket => qualifier.includes(bracket))) {
    return `${base} (${qualifier.replace(versionAbbreviation, 'version')})`
  }
  return key
}

function alternatives(title: string) {
  return new Set([trackTitleKey(title), ...title.split(bilingualSeparator).map(trackTitleKey)].filter(Boolean))
}

function sameTitle(a: string, b: string) {
  const right = alternatives(b)
  return [...alternatives(a)].some(title => right.has(title))
}

function versions(title: string, version = '') {
  const text = audioNameKey(`${title} ${version}`)
  return versionRules.flatMap(([label, pattern]) => pattern.test(text) || audioNameKey(version) === label ? [label] : []).join(',')
}

export function sameAudioVersion(a: AudioCandidate, b: Pick<AudioCandidate, 'title' | 'version'>) {
  return versions(a.title, a.version) === versions(b.title, b.version)
}

export function sufficientAudioTags(row: ScanRow) {
  return !!row.file && !!row.tags?.title?.trim() && !!row.tags.artists.length && !!row.tags.duration_ms
}

export function compatibleAudioDuration(row: ScanRow, candidate: AudioCandidate) {
  const duration = row.tags?.duration_ms
  return !!duration && !!candidate.duration
    && Math.abs(duration - candidate.duration) <= Math.min(5000, Math.max(2500, duration * 0.02))
}

export function strictAudioMatch(row: ScanRow, candidate: AudioCandidate) {
  const tags = row.tags
  if (!tags?.title || !tags.duration_ms || !candidate.duration) return false
  return sameTitle(withoutFeature(tags.title), withoutFeature(candidate.title))
    && sameAudioCredits(row, candidate)
    && versions(tags.title) === versions(candidate.title, candidate.version)
    && compatibleAudioDuration(row, candidate)
}

/** Reports the exact strict predicates separately; album is contextual evidence. */
export function strictAudioReasons(row: ScanRow, candidate: AudioCandidate): string[] {
  const tags = row.tags
  if (!tags?.title) return ['INSUFFICIENT_TAGS']
  const reasons: string[] = []
  if (!sameTitle(withoutFeature(tags.title), withoutFeature(candidate.title))) reasons.push('TITLE_MISMATCH')
  if (!sameAudioCredits(row, candidate)) reasons.push('CREDIT_MISMATCH')
  if (versions(tags.title) !== versions(candidate.title, candidate.version)) reasons.push('VERSION_MISMATCH')
  if (!compatibleAudioDuration(row, candidate)) reasons.push('DURATION_MISMATCH')
  if (tags.album?.trim() && albumTitleKey(tags.album) !== albumTitleKey(candidate.album ?? '')) reasons.push('ALBUM_KEY_DIFFERENT')
  return reasons
}

// Compilations can credit only the composer in one catalog and the composer,
// orchestra and singers in the file. Keep these as suggestions, never identity.
export function sameReleaseAudioSuggestion(row: ScanRow, candidate: AudioCandidate) {
  const tags = row.tags
  if ((candidate.kind !== 'canonical' && !candidate.edition) || !tags?.title || !tags.album?.trim() || !candidate.album?.trim()) return false
  const artists = new Set(tags.artists.flatMap(name => [name, ...name.split(creditSeparator)]).map(audioNameKey).filter(Boolean))
  return audioNameKey(tags.album) === audioNameKey(candidate.album)
    && sameTitle(tags.title, candidate.title)
    && versions(tags.title) === versions(candidate.title, candidate.version)
    && compatibleAudioDuration(row, candidate)
    && candidate.artists.some(name => artists.has(audioNameKey(name)))
}

const ranks: Record<AudioEvidence, number> = { digest: 0, mbid: 1, isrc: 2, catalog: 3, provider: 5, discography: 3 }

export function classifyLocalAudio(row: ScanRow, input: AudioCandidate[], partial = false): AudioMatch {
  const ranked = [...input].sort((a, b) => ranks[a.evidence] - ranks[b.evidence]
    || Number(audioNameKey(b.album ?? '') === audioNameKey(row.tags?.album ?? '')) - Number(audioNameKey(a.album ?? '') === audioNameKey(row.tags?.album ?? '')))
  const seen = new Set<string>()
  const candidates = ranked.filter((candidate) => {
    const id = `${candidate.kind}:${candidate.id}`
    if (seen.has(id)) return false
    seen.add(id)
    return true
  })
  const digest = candidates.filter(candidate => candidate.evidence === 'digest')
  if (digest.length > 1 || (digest.length === 1 && sufficientAudioTags(row) && digest[0]?.artists.length && !strictAudioMatch(row, digest[0]!)))
    return { state: 'conflict', candidates: digest.slice(0, 5) }
  if (digest.length || row.issues.includes('duplicate')) return { state: 'duplicate', candidates: digest }
  if (!sufficientAudioTags(row)) return { state: 'insufficient', candidates: [] }
  const exact = candidates.filter(candidate => candidate.evidence === 'mbid')
  const plausible = candidates.filter(candidate => strictAudioMatch(row, candidate))
  if (exact.length > 1 || exact.some(candidate => !plausible.includes(candidate)))
    return { state: 'conflict', candidates: exact.slice(0, 5) }
  if (exact.length === 1 && !partial) return { state: 'unique', candidates: exact }
  if (plausible.length) return { state: 'ambiguous', candidates: plausible.slice(0, 5) }
  const sameRelease = candidates.filter(candidate => sameReleaseAudioSuggestion(row, candidate))
  if (sameRelease.length) return { state: 'ambiguous', candidates: sameRelease.slice(0, 5) }
  const near = candidates.filter(candidate => row.tags?.title && sameTitle(row.tags.title, candidate.title)
    && credit(row.tags.artists) === credit(candidate.artists))
  if (near.length) return { state: 'conflict', candidates: near.slice(0, 5) }
  return { state: partial ? 'pending' : 'unknown', candidates: [] }
}
