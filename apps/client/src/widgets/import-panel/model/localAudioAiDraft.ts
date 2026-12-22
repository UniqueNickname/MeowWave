import type { AudioReviewChoice } from '../../../shared/platform'
import type { AudioMatch } from './localAudioMatching'
import { localAudioScan } from '../../../shared/platform'
import { canonicalAudioChoice } from './localAudioReview'

/** Fill only untouched, uniquely resolved AI rows; actual file copying is still
 * gated by the existing native review confirmation and Storage opt-in. */
export async function saveAiDraft(
  scan: string,
  matches: ReadonlyArray<{ index: number; match: AudioMatch }>,
  current: () => boolean,
  includeExact = false,
) {
  const candidates = matches.flatMap(({ index, match }) => {
    const candidate = match.state === 'unique' ? match.candidates[0] : undefined
    const choice = candidate && (candidate.evidence === 'discography' || includeExact && candidate.evidence === 'mbid') ? canonicalAudioChoice(candidate) : null
    return choice ? [{ index, choice }] : []
  })
  if (!candidates.length || !current()) return
  const reviewed = await localAudioScan({ operation: 'review', id: scan })
  if (!current() || reviewed.kind !== 'review' || reviewed.draft.confirmed) return
  const used = new Set(Object.values(reviewed.draft.decisions).flatMap(decision =>
    decision?.choice && !decision.excluded ? [decision.choice.recording_id] : []))
  const occurrences = new Map<string, number>()
  for (const { index, choice } of candidates) {
    if (reviewed.rows[index] !== 'ready' || reviewed.draft.decisions[index]?.excluded || reviewed.draft.decisions[index]?.choice) continue
    occurrences.set(choice.recording_id, (occurrences.get(choice.recording_id) ?? 0) + 1)
  }
  const choices: { index: number; choice: AudioReviewChoice }[] = candidates.filter(({ index, choice }) =>
    reviewed.rows[index] === 'ready'
    && !reviewed.draft.decisions[index]?.excluded && !reviewed.draft.decisions[index]?.choice
    && !used.has(choice.recording_id) && occurrences.get(choice.recording_id) === 1)
  if (!current() || !choices.length) return
  await localAudioScan({ operation: 'review_edit', id: scan, revision: reviewed.draft.revision, edit: { kind: 'accept', choices } })
}
