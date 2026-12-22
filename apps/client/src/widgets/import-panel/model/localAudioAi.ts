import type { ImportItemInput, ScanPage, ScanRow } from '../../../shared/platform'
import type { YandexAnalysisInput, YandexAnalysisResult } from '../../../shared/platform/imports'
import type { AudioCandidate, AudioMatch } from './localAudioMatching'
import { importMetadataPlan, previewImport } from '../../../shared/platform'
import { readDiscoveryTrackStates } from '../../../shared/platform/catalog'
import { importDiscoveryRecording } from '../../../shared/platform/discovery'
import { analyzeYandexImport } from '../../../shared/platform/imports'
import { waitForForegroundPlayback } from '../../../shared/platform/playbackPriority'
import { analyzeArtistSteps } from './artistImportAnalysis'
import { albumTitleKey, audioCreditNames, audioNameKey, compatibleAudioDuration, editionAudioSuggestion, sameAudioCredits, sameAudioVersion, strictAudioMatch, sufficientAudioTags } from './localAudioMatching'

type Selection = NonNullable<YandexAnalysisResult['choice']>
export interface FileAnalysisStatus { stage: 'artist' | 'track' | 'publish'; name: string }

const invalid = /[\p{Cc}\u2028-\u202E\u2066-\u2069]/gu
const text = (value: string, limit: number) => [...value.replace(invalid, ' ').trim()].slice(0, limit).join('')
const uuid = /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i
const PUBLISH_INTERVAL = 6500

/** The server receives selected tag metadata only, never path, filename, digest or audio. */
export function localAudioImportItem(row: ScanRow, index: number): ImportItemInput | undefined {
  if (!sufficientAudioTags(row) || row.issues.includes('duplicate')) return undefined
  const tags = row.tags!
  const title = text(tags.title!, 300)
  const artists = [...new Set(audioCreditNames(tags.title!, tags.artists).map(name => text(name, 128)).filter(Boolean))].slice(0, 20)
  const duration_ms = tags.duration_ms!
  if (!title || !artists.length || !Number.isSafeInteger(duration_ms) || duration_ms <= 0 || duration_ms > 86_400_000) return undefined
  return { line_id: `audio-${index}`, title, artists, duration_ms }
}

function candidateOf(choice: Selection): AudioCandidate {
  return {
    id: choice.id, kind: 'discovery', title: choice.title, artists: choice.artists,
    duration: choice.duration_ms, album: choice.album, provider: choice.source, evidence: 'discography',
  }
}

function safeFileChoice(row: ScanRow, candidate: AudioCandidate, partial: boolean) {
  const tags = row.tags!
  if (!compatibleAudioDuration(row, candidate) || !sameAudioVersion(candidate, { title: tags.title! })) return false
  // A tagged edition must not be silently changed to another album/single.
  if (tags.album?.trim() && (!candidate.album || albumTitleKey(candidate.album) !== albumTitleKey(tags.album))) return false
  if (strictAudioMatch(row, candidate)) return true
  // A server-selected localized title can use AI and a corroborated tagged
  // album, but an incomplete index or different credits cannot auto-bind audio.
  return !partial && !!tags.album?.trim()
    && sameAudioCredits(row, candidate)
}

function delay(ms: number, signal: AbortSignal) {
  if (ms <= 0 || signal.aborted) return Promise.resolve()
  return new Promise<void>((resolve) => {
    let timer: ReturnType<typeof setTimeout>
    const finish = () => { clearTimeout(timer); signal.removeEventListener('abort', finish); resolve() }
    timer = setTimeout(finish, ms)
    signal.addEventListener('abort', finish, { once: true })
  })
}

export function createLocalAudioAi(signal: AbortSignal, status: (value: FileAnalysisStatus) => void) {
  const current = () => !signal.aborted
  const jobId = crypto.randomUUID()
  const complete = new Set<string>()
  const unavailable = new Set<string>()
  let nextPublish = 0

  async function prepare(input: YandexAnalysisInput) {
    const key = audioNameKey(input.artist)
    if (complete.has(key)) return true
    if (unavailable.has(key)) return false
    status({ stage: 'artist', name: input.artist })
    if (!await analyzeArtistSteps(input, current)) {
      if (current()) unavailable.add(key)
      return false
    }
    complete.add(key)
    return true
  }

  async function resolve(input: YandexAnalysisInput, item: ImportItemInput, album?: string) {
    for (let attempt = 0; attempt < 2 && current(); attempt++) {
      if (!await prepare(input) || !await waitForForegroundPlayback(current)) return undefined
      status({ stage: 'track', name: item.title! })
      const result = await analyzeYandexImport({ ...input, track: {
        title: item.title!, artists: item.artists!, duration_ms: item.duration_ms, ...(album ? { album } : {}),
      } })
      if (!current()) return undefined
      if (!result.needs_analysis) return result
      complete.delete(audioNameKey(input.artist))
    }
  }

  async function materialize(row: ScanRow, candidate: AudioCandidate): Promise<AudioMatch | undefined> {
    const plan = await importMetadataPlan()
    if (!current() || !(plan as string[]).includes(candidate.provider ?? '')) return undefined
    const known = (await readDiscoveryTrackStates([candidate.id]))[candidate.id]
    if (!current() || known?.kind === 'ambiguous') return undefined
    let recording = known?.kind === 'known' ? known.recording : undefined
    let linkVerified = !!recording
    if (!recording) {
      await delay(nextPublish - Date.now(), signal)
      if (!current() || !await waitForForegroundPlayback(current)) return undefined
      status({ stage: 'publish', name: candidate.title })
      nextPublish = Date.now() + PUBLISH_INTERVAL
      recording = await importDiscoveryRecording(candidate.id, true)
      if (!current()) return undefined
      // The returned recording may have been merged into a canonical ID
      // from a different provider. Verify the exact discovery link in that case.
      if (recording.metadata?.discovery_id !== candidate.id
        || (row.tags?.album?.trim() && albumTitleKey(recording.metadata?.album_title ?? '') !== albumTitleKey(row.tags.album))) {
        const linked = (await readDiscoveryTrackStates([candidate.id]))[candidate.id]
        if (linked?.kind !== 'known' || linked.recording.id !== recording.id) return undefined
        linkVerified = true
      }
    }
    const selected: AudioCandidate = { ...candidate, id: recording.id, kind: 'canonical',
      title: recording.title, duration: recording.duration_ms, version: recording.version_kind,
      artists: recording.artists.map(artist => artist.name), album: recording.metadata?.album_title ?? candidate.album }
    if (!current() || !uuid.test(selected.id) || !compatibleAudioDuration(row, selected)
      || !sameAudioVersion(candidate, selected) || !candidate.duration || !selected.duration
      || Math.abs(candidate.duration - selected.duration) > 2500
      // A known canonical redirect cannot erase or substitute guest credits.
      || ((new Set(audioCreditNames(candidate.title, candidate.artists).map(audioNameKey)).size > 1
        || new Set(audioCreditNames(selected.title, selected.artists).map(audioNameKey)).size > 1) && !sameAudioCredits(row, selected))
      || (!linkVerified && row.tags?.album?.trim() && (!selected.album || albumTitleKey(row.tags.album) !== albumTitleKey(selected.album)))) return undefined
    return { state: 'unique', candidates: [selected] }
  }

  // A missing/partial artist index is not negative evidence. The ordinary
  // exact tagged release lookup can prove a recording independently. Use the
  // highest-priority enabled source, but never guess between two distinct IDs
  // within that source. The verified provider link survives a renamed album.
  async function confirmFallback(row: ScanRow, candidates: AudioCandidate[]): Promise<AudioMatch | undefined> {
    if (!current() || !row.file || !row.tags?.title || row.issues.includes('duplicate')) return undefined
    try {
      const plan: string[] = await importMetadataPlan()
      if (!current()) return undefined
      const album = row.tags.album?.trim()
      const valid = candidates.filter(candidate =>
        (candidate.kind === 'canonical' || candidate.kind === 'discovery' && !!candidate.provider)
        && (!candidate.provider || plan.includes(candidate.provider))
        && (!album || !!candidate.album && albumTitleKey(album) === albumTitleKey(candidate.album))
        && (strictAudioMatch(row, candidate) || !!album && sameAudioCredits(row, candidate) && editionAudioSuggestion(row, candidate)),
      )
      const rank = (candidate: AudioCandidate) => candidate.provider ? plan.indexOf(candidate.provider) : plan.length
      const best = Math.min(...valid.map(rank))
      const preferred = new Map(valid.filter(candidate => rank(candidate) === best).map(candidate => [candidate.id, candidate]))
      if (preferred.size !== 1) return undefined
      const candidate = { ...preferred.values().next().value!, evidence: 'discography' as const }
      if (candidate.kind === 'discovery') return await materialize(row, candidate)
      if (!uuid.test(candidate.id)) return undefined
      return { state: 'unique', candidates: [candidate] }
    } catch {
      return undefined
    }
  }

  return {
    confirmFallback,
    page(page: ScanPage) {
      const items = page.items.flatMap((row, i) => {
        const item = localAudioImportItem(row, page.offset + i)
        return item ? [item] : []
      })
      const byLine = new Map(items.map(item => [item.line_id, item]))
      let preview: Promise<string | undefined> | undefined
      const previewId = () => preview ??= (async () => {
        if (!items.length || !current() || !await waitForForegroundPlayback(current)) return undefined
        const response = await previewImport('local_files', items)
        return response?.preview?.id
      })().catch(() => undefined)

      return async (row: ScanRow, index: number): Promise<AudioMatch | undefined> => {
        const item = byLine.get(`audio-${index}`)
        if (!item || !current() || !navigator.onLine) return undefined
        const id = await previewId()
        if (!id || !current()) return undefined
        const album = text(row.tags?.album ?? '', 300)
        for (const artist of item.artists!) {
          if (!current()) return undefined
          try {
            const result = await resolve({ job_id: jobId, preview_id: id, artist }, item, album)
            if (!current()) return undefined
            if (!result?.choice) continue
            const candidate = candidateOf(result.choice)
            if (!safeFileChoice(row, candidate, Boolean(result.partial))) continue
            const matched = await materialize(row, candidate)
            if (matched) return matched
          } catch {
            // The existing local and provider matching remains available on
            // transient errors or when the server is an older version.
          }
        }
        return undefined
      }
    },
  }
}
