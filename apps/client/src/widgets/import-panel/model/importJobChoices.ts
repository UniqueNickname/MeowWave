import type { CatalogTrack, ImportItemInput } from '../../../shared/platform'
import type { ImportLookupRow } from './importJobTypes'
import type { BlockedProviders, MissingChoice } from './missingLookup'
import { requiresVerifiedImportIdentity } from '../../../features/import-collection'
import { checkMusicSource, importMetadataRelease, publishExternalRecording, readCatalogPage } from '../../../shared/platform'
import { importDiscoveryRecording } from '../../../shared/platform/discovery'
import { waitForForegroundPlayback } from '../../../shared/platform/playbackPriority'
import { groupMissingChoices, lookupMissingTrack, sameRecording } from './missingLookup'

const alternateVersion = /(?:^|[^\p{L}\p{N}])(?:live|remix|cover|karaoke|acoustic|instrumental|demo|edit|remaster(?:ed)?|extended|nightcore|slowed|sped)(?:$|[^\p{L}\p{N}])/iu

function nameKey(value: string) {
  return value.normalize('NFKC').trim().toLowerCase()
}

export function suggestedChoice(row: ImportLookupRow, item: ImportItemInput, album?: string) {
  if (row.recordingId || row.pending || row.failed || row.partial || requiresVerifiedImportIdentity(item)) return undefined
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
  if ((!album && !item.duration_ms) || requiresVerifiedImportIdentity(item)) return undefined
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
  const release = await importMetadataRelease(choice.id)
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
  row: ImportLookupRow, item: ImportItemInput, album: string | undefined,
  blocked: BlockedProviders, current: () => boolean,
): Promise<ImportLookupRow> {
  const pending = row.pending
  if (!pending) return row
  const { choice, operationId } = pending
  const next = { ...row, pending: undefined, failed: false }
  const failed = () => ({
    ...next, failed: true, automatic: false,
    choices: [...row.choices.filter(candidate => candidate.kind !== choice.kind || candidate.id !== choice.id), choice],
  })
  try {
    if (!await waitForForegroundPlayback(current)) return row
    let recordingId: string | undefined
    if (choice.kind === 'release') {
      recordingId = await releaseRecording(choice, item, current)
    } else if (choice.kind === 'discovery') {
      recordingId = (await importDiscoveryRecording(choice.id)).id
    } else if (choice.source) {
      const available = await checkMusicSource(choice.source).catch(() => false)
      if (!current()) return row
      if (!available) {
        const rejectedAudioIds = new Set([...row.rejectedAudioIds, choice.id])
        const searchedAudioProviders = new Set(row.searchedAudioProviders)
        const choices = row.choices.filter(candidate => candidate.id !== choice.id || candidate.kind !== choice.kind)
        const fallback = choices.length ? { choices, partial: false } : await lookupMissingTrack(item, album, blocked, current, {
          audioOnly: true, searchedAudioProviders, rejectedAudioIds,
        })
        return { ...next, choices: fallback.choices, partial: row.partial || fallback.partial,
          rejectedAudioIds: [...rejectedAudioIds], searchedAudioProviders: [...searchedAudioProviders], failed: true, automatic: false }
      }
      if (!await waitForForegroundPlayback(current)) return row
      recordingId = (await publishExternalRecording({
        title: choice.title,
        artists: choice.artists,
        duration_ms: choice.length ?? undefined,
        version_kind: 'unknown',
        source: { provider: choice.source.provider, external_key: choice.source.external_id },
      }, operationId)).id
    }
    if (!current()) return row
    return recordingId ? { ...next, recordingId } : failed()
  } catch {
    return failed()
  }
}
