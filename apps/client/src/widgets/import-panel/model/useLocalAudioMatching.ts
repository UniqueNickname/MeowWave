import type { Ref } from 'vue'
import type { ScanPage } from '../../../shared/platform'
import type { FileAnalysisStatus } from './localAudioAi'
import type { AlbumCache } from './localAudioAlbums'
import type { AudioCandidate, AudioMatch } from './localAudioMatching'
import type { ProviderCooldowns } from './missingLookup'
import { computed, onScopeDispose, ref, shallowReactive, shallowRef, watch } from 'vue'
import { localAudioScan } from '../../../shared/platform'
import { createLocalAudioAi } from './localAudioAi'
import { saveAiDraft } from './localAudioAiDraft'
import { matchLocalAudio } from './localAudioLookup'
import { needsAudioLookup } from './localAudioMatching'

const PAGE_SIZE = 50
const ONLINE_LOOKUP_LIMIT = 60

export function useLocalAudioMatching(selection: Ref<string | undefined>, inventory: Ref<ScanPage | undefined>) {
  const matching = ref(false)
  const completed = ref(0)
  const active = shallowRef<FileAnalysisStatus>()
  const error = ref(false)
  const matches = shallowReactive(new Map<number, AudioMatch>())
  const attempted = ref(false)
  const remaining = computed(() =>
    Math.max(0, (inventory.value?.total ?? 0) - matches.size)
    + [...matches.values()].filter(needsAudioLookup).length,
  )
  const unavailable = computed(() => [...matches.values()].some(match => match.issue === 'catalog' || match.issue === 'sources'))
  const offline = computed(() => [...matches.values()].some(match => match.issue === 'offline'))
  const cooldowns: ProviderCooldowns = new Map()
  let controller: AbortController | undefined

  function stop() {
    controller?.abort()
    controller = undefined
    matching.value = false
    active.value = undefined
  }
  watch(selection, () => {
    stop()
    matches.clear()
    completed.value = 0
    error.value = false
    attempted.value = false
    cooldowns.clear()
  }, { flush: 'sync' })
  onScopeDispose(stop)

  async function run(automatic = false) {
    const id = selection.value
    const initial = inventory.value
    if (!id || !initial?.end || !initial.total || matching.value) return false
    const run = new AbortController()
    controller = run
    matching.value = true
    attempted.value = true
    error.value = false
    const cache = new Map<string, AudioMatch>()
    const albums: AlbumCache = new Map()
    let remoteLookups = 0
    const borrowExternal = () => remoteLookups++ < ONLINE_LOOKUP_LIMIT
    const current = () => controller === run && !run.signal.aborted
    const ai = createLocalAudioAi(run.signal, value => { if (current()) active.value = value })
    try {
      for (let offset = 0; offset < initial.total && current(); offset += PAGE_SIZE) {
        const page = offset === initial.offset ? initial : await localAudioScan({ operation: 'page', id, offset })
        if (!current()) break
        if (page.kind !== 'page' || page.offset !== offset || !page.end) throw new Error('Invalid scan inventory')
        const needsMatch = (match: AudioMatch | undefined) => needsAudioLookup(match) || automatic && match?.state === 'ambiguous'
        if (page.items.every((_, index) => !needsMatch(matches.get(offset + index)))) continue
        const evidence = await localAudioScan({ operation: 'evidence', id, offset })
        if (!current()) break
        if (evidence.kind !== 'evidence') throw new Error('Invalid scan evidence')
        const matchAi = ai.page(page)
        const prepared: { index: number; match: AudioMatch }[] = []
        for (const [index, row] of page.items.entries()) {
          if (!current()) break
          const rowIndex = offset + index
          const old = matches.get(rowIndex)
          if (!needsMatch(old)) continue
          const assets: AudioCandidate[] = evidence.items.filter(item => item.index === rowIndex)
            .map(item => ({ ...item, kind: 'canonical', evidence: 'digest', version: item.version ?? undefined }))
          active.value = { stage: 'track', name: row.tags?.title || row.name }
          const next = await matchLocalAudio(row, assets, { signal: run.signal, cooldowns, borrowExternal, cache, albums, ai: row => matchAi(row, rowIndex),
            ...(automatic ? { confirmFallback: ai.confirmFallback } : {}) })
          if (!current()) break
          // A failed retry must not erase the earlier answer from a working source.
          const result = old?.state === 'unknown' && old.issue && next.state === 'pending' ? old : next
          matches.set(rowIndex, result)
          prepared.push({ index: rowIndex, match: result })
          active.value = undefined
          completed.value += Number(result.state !== 'pending') - Number(old !== undefined && old.state !== 'pending')
        }
        if (current()) {
          try { await saveAiDraft(id, prepared, current) } catch { if (current()) error.value = true }
        }
      }
      return current() && !error.value
    } catch {
      if (current()) error.value = true
      return false
    } finally {
      if (controller === run) {
        matching.value = false
        controller = undefined
        active.value = undefined
      }
    }
  }

  return { matching, matches, completed, active, attempted, remaining, unavailable, offline, error, run, stop }
}
