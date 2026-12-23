import type { CatalogTrack, ImportItemInput } from '../../../shared/platform'
import type { ImportLookupRow } from './importJobTypes'
import type { MissingChoice } from './missingLookup'
import { importMetadataPlan, importMetadataRelease, readCatalogPage  } from '../../../shared/platform'
import { importDiscoveryRecording } from '../../../shared/platform/discovery'
import { waitForForegroundPlayback } from '../../../shared/platform/playbackPriority'
import { diagnosticCode } from './importDiagnostics'
import { allowedChoices, groupMissingChoices, metadataChoiceSource, sameRecording } from './missingLookup'

const alternateVersion = /(?:^|[^\p{L}\p{N}])(?:live|remix|cover|karaoke|acoustic|instrumental|demo|edit|remaster(?:ed)?|extended|nightcore|slowed|sped)(?:$|[^\p{L}\p{N}])/iu

function nameKey(value: string) {
  return value.normalize('NFKC').trim().toLowerCase()
}

export function suggestedChoice(row: ImportLookupRow, item: ImportItemInput, album?: string) {
  if (row.recordingId || row.pending || row.failed || row.partial) return undefined
  const groups = groupMissingChoices(row.choices, album)
  const candidates = album ? groups.filter(group => group.matchesAlbum) : groups
  const choice = candidates[0]?.choice
  if (candidates.length !== 1 || !choice?.length || choice.versionHint
    || alternateVersion.test(choice.title) || alternateVersion.test(choice.album ?? '')
    || !sameRecording(item, choice.title, choice.artists, choice.length)) return undefined
  if (!album && !item.duration_ms) return undefined
  return choice
}

export function suggestedLocalChoice(item: ImportItemInput, candidates: CatalogTrack[], album?: string) {
  if (!album && !item.duration_ms) return undefined
  const matching = candidates.filter(candidate => {
    const candidateAlbum = candidate.metadata?.album_title ?? ''
    return (candidate.version_kind === 'original' || candidate.version_kind === 'unknown')
      && !!candidate.duration_ms && !alternateVersion.test(candidate.title) && !alternateVersion.test(candidateAlbum)
      && (!album || nameKey(candidateAlbum) === nameKey(album))
      && sameRecording(item, candidate.title, candidate.artists.map(artist => artist.name), candidate.duration_ms)
  })
  // Without an album, a known original recording is required.
  const choice = matching[0]
  return matching.length === 1 && (album || choice?.version_kind === 'original') ? choice?.id : undefined
}

async function releaseRecording(choice: MissingChoice, item: ImportItemInput, current: () => boolean) {
  if (!await waitForForegroundPlayback(current)) return undefined
  const release = await importMetadataRelease(choice.id, true)
  if (!current()) return undefined
  const destination = { kind: 'release' as const, id: release.id, title: release.title }
  const matches = new Map<string, CatalogTrack>()
  let cursor: string | null = null
  const seen = new Set<string | null>()
  do {
    if (!current() || seen.has(cursor) || seen.size >= 20) return undefined
    seen.add(cursor)
    if (!await waitForForegroundPlayback(current)) return undefined
    const page = await readCatalogPage(destination, cursor)
    for (const entry of page.items) {
      if (entry.kind === 'recording' && sameRecording(
        { ...item, title: choice.title, artists: choice.artists, duration_ms: choice.length ?? item.duration_ms },
        entry.recording.title, entry.recording.artists.map(artist => artist.name), entry.recording.duration_ms,
      )) matches.set(entry.recording.id, entry.recording)
    }
    cursor = page.next_cursor
  } while (cursor)
  return matches.size === 1 ? matches.values().next().value?.id : undefined
}

export async function publishChoice(
  row: ImportLookupRow, item: ImportItemInput, current: () => boolean, diagnostic?: (code: string) => void,
): Promise<ImportLookupRow> {
  const pending = row.pending
  if (!pending) return row
  const { choice } = pending
  const next = { ...row, pending: undefined, failed: false }
  try {
    if (!await waitForForegroundPlayback(current)) return row
    const plan = await importMetadataPlan()
    if (!current()) return row
    next.choices = allowedChoices(row.choices, plan)
    const provider = metadataChoiceSource(choice)
    if (!provider || !plan.includes(provider)) {
      diagnostic?.('PROVIDER_DISABLED')
      return { ...next, disabled: true, failed: true, automatic: false }
    }
    const recordingId = choice.kind === 'release'
      ? await releaseRecording(choice, item, current)
      : (await importDiscoveryRecording(choice.id, true)).id
    if (!current()) return row
    diagnostic?.(recordingId ? 'CATALOG_PUBLISHED' : 'CATALOG_NO_RECORDING')
    return recordingId ? { ...next, recordingId } : { ...next, failed: true, automatic: false }
  } catch (reason) {
    diagnostic?.(diagnosticCode(reason))
    return { ...next, partial: true, failed: true, automatic: false }
  }
}
