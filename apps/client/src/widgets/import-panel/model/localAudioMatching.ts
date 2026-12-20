import type { ScanRow } from '../../../shared/platform'
import type { AudioAlbum } from './localAudioAlbums'

export type AudioEvidence = 'digest' | 'mbid' | 'isrc' | 'catalog' | 'snapshot' | 'provider'
export type AudioMatchState = 'unique' | 'ambiguous' | 'unknown' | 'duplicate' | 'conflict' | 'insufficient' | 'pending'
export interface AudioCandidate {
  id: string
  kind: 'canonical' | 'snapshot' | 'discovery' | 'release'
  title: string
  artists: string[]
  duration?: number | null
  version?: string
  album?: string | null
  evidence: AudioEvidence
  provider?: string
  edition?: AudioAlbum
}
export type AudioLookupIssue = 'offline' | 'catalog' | 'sources' | 'deferred'
export interface AudioMatch { state: AudioMatchState; candidates: AudioCandidate[]; issue?: AudioLookupIssue }

export function needsAudioLookup(match: AudioMatch | undefined) {
  return !match || match.state === 'pending' || (match.state === 'unknown' && !!match.issue)
}

const whitespace = /\s+/g
const creditSeparator = /[,;]\s+/u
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

function credit(values: string[]) {
  const keys = new Set(values.map(audioNameKey).filter(Boolean))
  return [...keys].sort().join('\u001F')
}

function alternatives(title: string) {
  return new Set([audioNameKey(title), ...title.split(bilingualSeparator).map(audioNameKey)].filter(Boolean))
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
  return sameTitle(tags.title, candidate.title)
    && !!credit(tags.artists)
    && credit(tags.artists) === credit(candidate.artists)
    && versions(tags.title) === versions(candidate.title, candidate.version)
    && compatibleAudioDuration(row, candidate)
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

const ranks: Record<AudioEvidence, number> = { digest: 0, mbid: 1, isrc: 2, catalog: 3, snapshot: 4, provider: 5 }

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
