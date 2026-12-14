import type { ImportPreviewResult } from '../../../shared/platform'
import type { ImportJob, ImportLookupRow } from './importJobTypes'
import type { MissingChoice } from './missingLookup'
import { groupMissingChoices } from './missingLookup'

export type ReviewState = 'found' | 'missing' | 'pending' | 'resolved' | 'skipped'
type PreviewItem = ImportPreviewResult['preview']['items'][number]

export interface ReviewCandidate {
  key: string
  target: { kind: 'local'; id: string } | { kind: 'external'; choice: MissingChoice }
  title: string
  artists: string[]
  album?: string | null
  length?: number | null
  version?: string
  versionHint?: string
  artwork?: string | null
  downloaded: boolean
  selected: boolean
  matchesAlbum: boolean
  count: number
}

export interface ReviewRow {
  item: PreviewItem
  album?: string
  state: ReviewState
  candidates: ReviewCandidate[]
  automatic: boolean
  lookup?: ImportLookupRow
  duplicate: boolean
}

function albumMatches(left?: string | null, right?: string) {
  return !!left && !!right && left.normalize('NFKC').trim().toLowerCase() === right.normalize('NFKC').trim().toLowerCase()
}

export function importReviewRows(job: ImportJob, downloadedIds: ReadonlySet<string>): ReviewRow[] {
  return (job.report?.preview.items ?? []).map((item) => {
    const line = item.line_id
    const album = job.sourceAlbums?.[line]
    const lookup = job.rows[line]
    const selected = job.selected[line]
    const duplicate = item.state === 'duplicate'
    const local = item.state === 'probable'
    const candidates: ReviewCandidate[] = local
      ? (item.candidates ?? []).map(candidate => ({
          key: `local:${candidate.id}`, target: { kind: 'local', id: candidate.id },
          title: candidate.title, artists: candidate.artists.map(artist => artist.name),
          album: candidate.metadata?.album_title, length: candidate.duration_ms,
          version: candidate.version_kind, downloaded: downloadedIds.has(candidate.id),
          selected: selected === candidate.id, matchesAlbum: albumMatches(candidate.metadata?.album_title, album), count: 1,
        }))
      : groupMissingChoices(lookup?.choices ?? [], album, !lookup?.failed).map(({ choice, count, matchesAlbum }) => ({
          key: `${choice.kind}:${choice.id}`, target: { kind: 'external', choice },
          title: choice.title, artists: choice.artists, album: choice.album, length: choice.length,
          versionHint: choice.versionHint, artwork: choice.artwork, downloaded: false,
          selected: false, matchesAlbum, count,
        }))
    let state: ReviewState
    if (duplicate || selected === '') state = 'skipped'
    else if (item.state === 'exact' || selected || lookup?.recordingId) state = 'resolved'
    else if (local) state = candidates.length ? 'found' : 'missing'
    else if (!lookup || lookup.pending) state = 'pending'
    else state = candidates.length ? 'found' : 'missing'
    return { item, album, state, candidates: lookup?.recordingId || duplicate ? [] : candidates, automatic: !!job.autoSelected?.[line] || !!lookup?.automatic, lookup, duplicate }
  })
}
