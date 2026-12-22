import type { AudioReviewDraft, AudioReviewEdit, AudioReviewFlag } from '../../../shared/platform'
import type { AudioAlbum } from './localAudioAlbums'
import type { AudioCandidate, AudioMatch } from './localAudioMatching'
import { importDiscoveryRecording } from '../../../shared/platform/discovery'
import { waitForForegroundPlayback } from '../../../shared/platform/playbackPriority'
import { audioNameKey, sameAudioVersion } from './localAudioMatching'
import { canonicalAudioChoice } from './localAudioReview'

const IMPORT_INTERVAL = 6500

export interface AlbumReviewGroup {
  edition: AudioAlbum
  rows: { index: number; candidate: AudioCandidate }[]
  provider?: string
}

export function albumReviewGroups(matches: ReadonlyMap<number, AudioMatch>, flags: readonly AudioReviewFlag[], draft: AudioReviewDraft) {
  const groups = new Map<string, AlbumReviewGroup>()
  const used = new Set(Object.values(draft.decisions).flatMap(row => row?.choice && !row.excluded ? [row.choice.recording_id] : []))
  for (const [index, result] of matches) {
    if (flags[index] !== 'ready' || draft.decisions[index]?.excluded || draft.decisions[index]?.choice) continue
    const editions = new Map<string, AudioCandidate[]>()
    for (const candidate of result.candidates) {
      if (!candidate.edition || used.has(candidate.id)) continue
      const key = candidate.edition.id
      editions.set(key, [...(editions.get(key) ?? []), candidate])
    }
    for (const [key, candidates] of editions) {
      const candidate = candidates[0]
      if (candidates.length !== 1 || !candidate?.edition) continue
      const group = groups.get(key) ?? { edition: candidate.edition, rows: [], provider: candidate.provider }
      group.provider ??= candidate.provider
      group.rows.push({ index, candidate })
      groups.set(key, group)
    }
  }
  return [...groups.values()].flatMap((group) => {
    const counts = new Map<string, number>()
    for (const { candidate } of group.rows) counts.set(candidate.id, (counts.get(candidate.id) ?? 0) + 1)
    const rows = group.rows.filter(({ candidate }) => counts.get(candidate.id) === 1)
    return rows.length ? [{ ...group, rows }] : []
  }).sort((a, b) => (a.edition.priority ?? Infinity) - (b.edition.priority ?? Infinity) || b.rows.length - a.rows.length)
}

function pause(ms: number, signal: AbortSignal) {
  if (signal.aborted || ms <= 0) return Promise.resolve()
  return new Promise<void>((resolve) => {
    let timer: ReturnType<typeof setTimeout>
    const finish = () => {
      clearTimeout(timer)
      signal.removeEventListener('abort', finish)
      resolve()
    }
    timer = setTimeout(finish, ms)
    signal.addEventListener('abort', finish, { once: true })
  })
}

export async function applyAudioAlbum(
  group: AlbumReviewGroup,
  edit: (change: AudioReviewEdit) => Promise<boolean>,
  signal: AbortSignal,
  applied: (count: number) => void,
) {
  let written = 0
  let nextImport = 0
  const current = () => !signal.aborted
  for (const { index, candidate } of group.rows) {
    if (!current()) break
    let recording = candidate
    if (candidate.kind === 'discovery') {
      await pause(nextImport - Date.now(), signal)
      if (!current() || !await waitForForegroundPlayback(current)) break
      nextImport = Date.now() + IMPORT_INTERVAL
      const fetched = await importDiscoveryRecording(candidate.id, true)
      if (!current()) break
      if (fetched.metadata?.discovery_id !== candidate.id
        || fetched.metadata.discovery_album_id !== group.edition.id
        || audioNameKey(fetched.title) !== audioNameKey(candidate.title)
        || !sameAudioVersion(candidate, { title: fetched.title, version: fetched.version_kind })
        || !fetched.duration_ms || !candidate.duration || Math.abs(fetched.duration_ms - candidate.duration) > 2500)
        throw new Error('Recording changed in the selected edition')
      recording = { ...candidate, kind: 'canonical', id: fetched.id, title: fetched.title }
    }
    const choice = canonicalAudioChoice(recording)
    if (!choice || !await edit({ kind: 'choose', index, choice })) throw new Error('Could not save album choice')
    applied(++written)
  }
}
