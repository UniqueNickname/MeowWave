import type { AudioOrigin, AudioReviewChoice, AudioReviewDraft, AudioReviewFlag, ScanRow } from '../../../shared/platform'
import type { AudioCandidate, AudioMatch } from './localAudioMatching'
import { AUDIO_ORIGIN_MAX } from '../../../shared/platform'
import { compatibleAudioDuration, sameAudioVersion, strictAudioMatch } from './localAudioMatching'

export const audioReviewStates = ['matched', 'ambiguous', 'unknown', 'duplicate', 'error', 'incomplete', 'pending', 'excluded'] as const
export type AudioReviewState = typeof audioReviewStates[number]
export type AudioReviewFilter = AudioReviewState | 'all'

export function reviewState(flag: AudioReviewFlag, match: AudioMatch | undefined, draft: AudioReviewDraft, index: number): AudioReviewState {
  const decision = draft.decisions[index]
  if (decision?.excluded) return 'excluded'
  if (flag === 'error') return 'error'
  if (flag === 'duplicate' || match?.state === 'duplicate') return 'duplicate'
  if (decision?.choice || match?.state === 'unique') return 'matched'
  if (match?.state === 'conflict' || match?.state === 'ambiguous') return 'ambiguous'
  if (match?.state === 'unknown' || match?.state === 'insufficient') return 'unknown'
  return match?.issue && match.issue !== 'deferred' ? 'incomplete' : 'pending'
}

export function reviewGroups(flags: readonly AudioReviewFlag[], matches: ReadonlyMap<number, AudioMatch>, draft: AudioReviewDraft) {
  const groups: Record<AudioReviewFilter, number[]> = {
    all: [], matched: [], ambiguous: [], unknown: [], duplicate: [], error: [], incomplete: [], pending: [], excluded: [],
  }
  flags.forEach((flag, index) => {
    groups.all.push(index)
    groups[reviewState(flag, matches.get(index), draft, index)].push(index)
  })
  return groups
}

export function effectiveOrigin(batch: string | null, origin: AudioOrigin | undefined) {
  return origin?.kind === 'custom' ? origin.value : origin?.kind === 'local' ? null : batch
}

const invalidOriginCharacter = /[\p{Cc}\u2028-\u202E\u2066-\u2069]/u
const unsafeTitleCharacters = /[\p{Cc}\u2028-\u202E\u2066-\u2069]/gu
const canonicalUuid = /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i

export function validOrigin(text: string) {
  return !invalidOriginCharacter.test(text) && [...text.trim()].length <= AUDIO_ORIGIN_MAX
}

export function canonicalAudioChoice(candidate: AudioCandidate): AudioReviewChoice | null {
  if (candidate.kind !== 'canonical' || !canonicalUuid.test(candidate.id)) return null
  const display = [candidate.title, candidate.album, candidate.artists.join(', ')].filter(Boolean).join(' · ')
  const title = [...display.replace(unsafeTitleCharacters, ' ').trim()].slice(0, 300).join('')
  return title ? { recording_id: candidate.id, title } : null
}

export function selectableAudioCandidate(row: ScanRow, candidate: AudioCandidate) {
  // Provider and snapshot references are not canonical recording IDs.
  return !!canonicalAudioChoice(candidate) && (strictAudioMatch(row, candidate)
    || (candidate.evidence === 'discography' && !!row.tags?.title
      && compatibleAudioDuration(row, candidate) && sameAudioVersion(candidate, { title: row.tags.title })))
}

export function manualAudioCandidate(row: ScanRow, candidate: AudioCandidate) {
  // An explicit search can repair incorrect filename/title/artist tags, but
  // cannot activate a streaming suggestion or silently accept another length.
  return !!row.file && !!canonicalAudioChoice(candidate) && compatibleAudioDuration(row, candidate)
}

export function audioChoices(draft: AudioReviewDraft) {
  const choices = new Map<string, number[]>()
  for (const [index, decision] of Object.entries(draft.decisions)) {
    if (!decision?.choice || decision.excluded) continue
    const id = decision.choice.recording_id
    const previous = choices.get(id) ?? []
    previous.push(Number(index))
    choices.set(id, previous)
  }
  return { count: [...choices.values()].reduce((count, indices) => count + indices.length, 0),
    repeated: new Set([...choices.values()].filter(indices => indices.length > 1).flat()) }
}
