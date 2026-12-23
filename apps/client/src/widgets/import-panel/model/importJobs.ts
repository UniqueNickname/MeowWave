import type { InjectionKey } from 'vue'
import type { ImportJob, ImportJobInput } from './importJobTypes'
import type { MissingChoice, ProviderCooldowns } from './missingLookup'
import type { YandexStage } from './yandexAutomatic'
import { computed, inject, provide, ref } from 'vue'
import { confirmImport, importMetadataPlan, previewImport, readImportMetadataConfig, updateLibrarySnapshot } from '../../../shared/platform'
import { readImportJobs, saveImportJobs } from '../../../shared/platform/imports'
import { logFailure, logImport } from './importDiagnostics'
import { publishChoice, suggestedChoice, suggestedLocalChoice } from './importJobChoices'
import { automaticCollectionSource, canEditMatches, canUpgradeFileCollection, missingRows, readyCount, upgradeFileCollection } from './importJobTypes'
import { allowedChoices, lookupMissingTrack } from './missingLookup'
import { runYandexAutomatic } from './yandexAutomatic'
import { appendYandexPlaylist, ensureYandexPlaylist } from './yandexPlaylist'

interface JobStorage {
  load: () => Promise<{ scope: string; jobs: unknown[]; log_directory?: string; log_failed?: boolean }>
  save: (scope: string, jobs: unknown[]) => Promise<void | { log_directory?: string; log_failed?: boolean }>
}

const MAX_JOBS = 8
const IMPORT_INTERVAL = 6500
const durableStorage: JobStorage = { load: readImportJobs, save: saveImportJobs }

function validJob(value: unknown): value is ImportJob {
  if (!value || typeof value !== 'object') return false
  const job = value as Partial<ImportJob>
  return typeof job.id === 'string' && typeof job.title === 'string' && typeof job.playlistId === 'string'
    && Array.isArray(job.items) && job.items.length > 0 && job.items.length <= 1000
    && !!job.rows && !!job.selected && ['queued', 'running', 'paused', 'review', 'confirming', 'completed', 'error'].includes(job.phase ?? '')
}

export function createImportJobs(storage?: JobStorage, publishLibrary = () => updateLibrarySnapshot(crypto.randomUUID())) {
  const jobs = ref<ImportJob[]>([])
  const cooldowns: ProviderCooldowns = new Map()
  const openId = ref<string | null>(null)
  const activeLine = ref<string | null>(null)
  const activeArtist = ref<string | null>(null)
  const activeStage = ref<YandexStage | null>(null)
  const activeJobId = ref<string | null>(null)
  const loading = ref(false)
  const storageFailed = ref(false)
  const logDirectory = ref<string>()
  const logFailed = ref(false)
  const available = ref(!storage)
  const openJob = computed(() => jobs.value.find(job => job.id === openId.value))
  let scope: string | null = null
  let profile: string | null = null
  let epoch = 0
  let working = false
  let writes = Promise.resolve()
  let lastCatalogImport = 0

  function checkpoint(): Promise<boolean> {
    if (!storage) return Promise.resolve(true)
    if (!scope) return Promise.resolve(false)
    const expected = scope
    const generation = epoch
    const snapshot: unknown[] = JSON.parse(JSON.stringify(jobs.value))
    const result = writes.then(async () => {
      if (generation !== epoch) return false
      try {
        const saved = await storage.save(expected, snapshot)
        if (generation === epoch && saved) { logDirectory.value = saved.log_directory; logFailed.value = !!saved.log_failed }
        return generation === epoch
      } catch {
        if (generation === epoch) storageFailed.value = true
        return false
      }
    })
    writes = result.then(() => {})
    return result
  }

  function queueAutomatic(job: ImportJob) {
    if (!job.report || job.report.previously_applied || job.confirmation) return false
    let changed = false
    for (const item of job.report.preview.items) {
      const line = item.line_id
      const album = job.sourceAlbums?.[line]
      if (item.state === 'probable' && job.selected[line] === undefined) {
        const id = suggestedLocalChoice(item.payload, item.candidates ?? [], album)
        if (id) {
          job.selected = { ...job.selected, [line]: id }
          job.autoSelected = { ...job.autoSelected, [line]: id }
          changed = true
        }
      }
      if (job.selected[line] === '' || (item.state !== 'unmatched' && item.state !== 'unavailable')) continue
      const row = job.rows[line]
      if (!row) continue
      const choice = suggestedChoice(row, item.payload, album)
      if (!choice) continue
      job.rows = { ...job.rows, [line]: { ...row, automatic: true, pending: { choice, operationId: crypto.randomUUID() } } }
      changed = true
    }
    return changed
  }

  async function setProfile(key: string | null) {
    if (!storage || (key === profile && !storageFailed.value)) return
    const generation = ++epoch
    profile = key
    scope = null
    jobs.value = []
    openId.value = null
    available.value = false
    storageFailed.value = false
    logDirectory.value = undefined
    logFailed.value = false
    lastCatalogImport = 0
    cooldowns.clear()
    loading.value = !!key
    if (!key) return
    try {
      await writes
      const saved = await storage.load()
      if (generation !== epoch) return
      if (!Array.isArray(saved.jobs) || !saved.jobs.every(validJob)) throw new Error('Invalid import checkpoint')
      scope = saved.scope
      logDirectory.value = saved.log_directory
      logFailed.value = !!saved.log_failed
      jobs.value = saved.jobs.map(job => ({ ...job, phase: job.phase === 'running' ? 'queued' : job.phase }))
      const legacy = jobs.value.filter(canUpgradeFileCollection)
      if (legacy.length) {
        // Refresh the current server setting; do not rely on the version of
        // the client that originally created the checkpoint.
        const config = await readImportMetadataConfig().catch(() => null)
        if (generation !== epoch) return
        const upgraded = legacy.filter(job => automaticCollectionSource(job.source, config?.ai_enabled === true))
        for (const job of upgraded) upgradeFileCollection(job)
        if (upgraded.length && !await checkpoint()) return
      }
      if (!await refreshSavedChoices(jobs.value, () => generation === epoch)) return
      available.value = true
      // Saved review jobs can gain confident matches without another search.
      for (const job of jobs.value) {
        if (!job.autoYandex && job.phase === 'review' && queueAutomatic(job)) job.phase = 'queued'
      }
    } catch {
      if (generation === epoch) storageFailed.value = true
    } finally {
      if (generation === epoch) {
        loading.value = false
        kick()
      }
    }
  }

  function start(input: ImportJobInput, title: string, alsoLike: boolean, aiEnabled = false) {
    if (!available.value || storageFailed.value || jobs.value.length >= MAX_JOBS || !input.items.length || input.items.length > 1000 || !title.trim()) return undefined
    const job: ImportJob = {
      ...JSON.parse(JSON.stringify(input)) as ImportJobInput,
      id: crypto.randomUUID(), title: title.trim(), alsoLike, phase: 'queued',
      report: null, result: null, rows: {}, selected: {}, ...(automaticCollectionSource(input.source, aiEnabled) ? { autoYandex: true } : {}), playlistId: crypto.randomUUID(),
    }
    logImport(job, 'job', 'CREATED')
    jobs.value = [job, ...jobs.value]
    openId.value = job.id
    void checkpoint().then(kick)
    return job.id
  }

  function setTitle(job: ImportJob, value: string) {
    if (job.confirmation || job.phase === 'completed') return
    job.title = value.slice(0, 200)
    void checkpoint()
  }

  function setAlsoLike(job: ImportJob, value: boolean) {
    if (job.confirmation || job.phase === 'completed') return
    job.alsoLike = value
    void checkpoint()
  }

  function select(job: ImportJob, line: string, id: string) {
    if (!canEditMatches(job) || storageFailed.value || !available.value || job.rows[line]?.pending) return
    job.selected = { ...job.selected, [line]: id }
    if (job.autoSelected?.[line]) {
      const rest = { ...job.autoSelected }
      delete rest[line]
      job.autoSelected = rest
    }
    void checkpoint()
  }

  function pause(job: ImportJob) {
    if (job.phase !== 'running' && job.phase !== 'queued') return
    job.phase = 'paused'
    void checkpoint()
  }

  function resume(job: ImportJob, retryMissing = false) {
    if (activeJobId.value === job.id || !available.value) return
    storageFailed.value = false
    job.error = false
    job.lastFailure = undefined
    logImport(job, 'job', 'RESUMED')
    if (retryMissing) {
      job.rows = Object.fromEntries(Object.entries(job.rows).filter(([line, row]) => job.selected[line] === '' || row.recordingId || row.pending || (row.choices.length && !row.failed && !row.partial)))
    }
    job.phase = job.confirmation && (!job.autoYandex || !job.result) ? 'confirming' : 'queued'
    void checkpoint().then(kick)
  }

  function retryYandex(job: ImportJob) {
    if (!job.autoYandex || job.phase !== 'completed' || !job.result || !available.value) return
    const retry = new Set(Object.entries(job.yandexDone ?? {}).filter(([, state]) => state !== 'imported').map(([line]) => line))
    if (!retry.size) return
    job.rows = Object.fromEntries(Object.entries(job.rows).filter(([line]) => !retry.has(line)))
    job.selected = Object.fromEntries(Object.entries(job.selected).filter(([line]) => !retry.has(line)))
    job.yandexDone = Object.fromEntries(Object.entries(job.yandexDone ?? {}).filter(([line]) => !retry.has(line)))
    job.yandexRetry = true
    job.yandexRetryRequest = undefined
    job.error = false
    job.lastFailure = undefined
    logImport(job, 'job', 'RETRY_MISSING')
    job.phase = 'queued'
    void checkpoint().then(kick)
  }

  function choose(job: ImportJob, line: string, choice: MissingChoice) {
    const row = job.rows[line]
    if (!canEditMatches(job) || storageFailed.value || !available.value || !row || row.recordingId || row.pending || !row.choices.some(candidate => candidate.kind === choice.kind && candidate.id === choice.id)) return
    if (job.selected[line] === '') {
      const selected = { ...job.selected }
      delete selected[line]
      job.selected = selected
    }
    job.rows = { ...job.rows, [line]: { ...row, failed: false, automatic: false, pending: { choice, operationId: crypto.randomUUID() } } }
    if (job.phase === 'review') job.phase = 'queued'
    void checkpoint().then(kick)
  }

  function apply(job: ImportJob) {
    if (job.phase !== 'review' || !job.title.trim() || !readyCount(job)) return
    job.phase = 'confirming'
    job.error = false
    void checkpoint().then(kick)
  }

  function remove(job: ImportJob) {
    if (activeJobId.value === job.id || job.phase === 'queued' || job.phase === 'confirming' || job.confirmation && !job.result) return
    jobs.value = jobs.value.filter(item => item.id !== job.id)
    if (openId.value === job.id) openId.value = null
    void checkpoint()
  }

  async function refreshSavedChoices(items: ImportJob[], current: () => boolean) {
    const unresolved = items.flatMap(job => Object.entries(job.rows).flatMap(([line, row]) =>
      !row.recordingId && (row.choices.length || row.pending) ? [{ job, line, row }] : [],
    ))
    if (!unresolved.length) return current()
    const plan = await importMetadataPlan().catch(() => null)
    if (!current()) return false
    for (const { job, line, row } of unresolved) {
      // A user may have changed the row while the plan request was in flight.
      if (job.rows[line] !== row) continue
      const choices = allowedChoices(row.choices, plan ?? [])
      const pending = row.pending && choices.some(choice => choice.id === row.pending?.choice.id && choice.kind === row.pending?.choice.kind)
        ? row.pending : undefined
      job.rows[line] = { ...row, choices, pending, partial: row.partial || !plan,
        disabled: !!plan && !choices.length, automatic: !!pending && row.automatic }
    }
    return checkpoint()
  }

  async function beforePublish(current: () => boolean) {
    const delay = Math.max(0, lastCatalogImport + IMPORT_INTERVAL - Date.now())
    if (delay) await new Promise(resolve => setTimeout(resolve, delay))
    if (!current()) return false
    lastCatalogImport = Date.now()
    return true
  }

  async function scan(job: ImportJob, current: () => boolean) {
    if (canUpgradeFileCollection(job)) {
      const config = await readImportMetadataConfig()
      if (!current()) return
      if (automaticCollectionSource(job.source, config?.ai_enabled === true)) {
        upgradeFileCollection(job)
        if (!await checkpoint()) return
      }
    }
    if (!await refreshSavedChoices([job], current)) return
    if (!job.report) {
      const report = await previewImport(job.source, job.items).catch(reason => { if (current()) logFailure(job, 'preview', reason); throw reason })
      if (!current()) return
      job.report = report
      if (!await checkpoint()) return
    }
    if (job.report.previously_applied) {
      job.phase = 'completed'
      await checkpoint()
      return
    }
    if (job.autoYandex) {
      const writer = { current, checkpoint, published: publishLibrary }
      // An upgraded, already-running job retains its analyzed rows.
      if (!await ensureYandexPlaylist(job, writer) || !await appendYandexPlaylist(job, writer)) return
      await runYandexAutomatic(job, {
        current, checkpoint, cooldowns, beforePublish: () => beforePublish(current),
        append: () => appendYandexPlaylist(job, writer),
        status: (line, artist, stage) => { activeLine.value = line; activeArtist.value = artist; activeStage.value = stage; logImport(job, stage, 'STARTED', line) },
      })
      if (current() && await appendYandexPlaylist(job, writer)) {
        job.yandexRetry = false
        logImport(job, 'job', 'COMPLETED')
        job.phase = 'completed'
        await checkpoint()
      }
      return
    }
    // Select the next operation after each checkpoint so that choices made
    // during lookup are processed without restarting or running in parallel.
    const items = missingRows(job)
    if (queueAutomatic(job) && !await checkpoint()) return
    while (current()) {
      const item = items.find(item => job.rows[item.line_id]?.pending)
        ?? items.find(item => !job.rows[item.line_id])
      if (!item) break
      activeLine.value = item.line_id
      const row = job.rows[item.line_id]
      if (!row?.pending) {
        const result = await lookupMissingTrack(item.payload, job.sourceAlbums?.[item.line_id], cooldowns, current, false, (code, provider, count) => logImport(job, 'lookup', code, item.line_id, provider, count))
        if (!current()) return
        const lookedUp = result
        const choice = suggestedChoice(lookedUp, item.payload, job.sourceAlbums?.[item.line_id])
        job.rows = { ...job.rows, [item.line_id]: choice
          ? { ...lookedUp, automatic: true, pending: { choice, operationId: crypto.randomUUID() } }
          : lookedUp }
        if (!await checkpoint()) return
        continue
      }
      if (!await checkpoint() || !current()) return
      if (!await beforePublish(current)) return
      const result = await publishChoice(row, item.payload, current, code => logImport(job, 'publish', code, item.line_id))
      if (!current()) return
      job.rows = { ...job.rows, [item.line_id]: result }
      if (!await checkpoint()) return
    }
    if (current()) {
      logImport(job, 'job', 'REVIEW_READY')
      job.phase = 'review'
      await checkpoint()
    }
  }

  async function confirmYandexRetry(job: ImportJob, current: () => boolean) {
    if (!job.result) throw new Error('Missing original import result')
    if (!job.yandexRetryRequest) {
      const already = new Set(job.result.imported.map(item => item.line_id))
      const resolutions = Object.entries(job.rows).flatMap(([line, row]) =>
        !already.has(line) && row.recordingId ? [{ line_id: line, recording_id: row.recordingId }] : [])
      if (!resolutions.length) {
        job.yandexRetry = false
        job.phase = 'completed'
        await checkpoint()
        return
      }
      job.yandexRetryRequest = {
        preview_id: job.result.preview_id, operation_id: crypto.randomUUID(), playlist_id: job.result.playlist.id,
        title: job.title, resolutions, skip: [], also_like: job.alsoLike, retry_yandex: true,
      }
      if (!await checkpoint() || !current()) return
    }
    const result = await confirmImport(job.yandexRetryRequest)
    if (!current()) return
    job.result = result
    job.yandexRetry = false
    job.yandexRetryRequest = undefined
    job.phase = 'completed'
    if (!await checkpoint()) return
    try { await publishLibrary() }
    catch { job.syncFailed = true; await checkpoint() }
  }

  async function confirm(job: ImportJob, current: () => boolean) {
    if (job.yandexRetry) return confirmYandexRetry(job, current)
    // Persist the exact request before sending it: a lost response can be replayed.
    if (!job.confirmation) {
      const report = await previewImport(job.source, job.items).catch(reason => { if (current()) logFailure(job, 'preview', reason); throw reason })
      if (!current()) return
      job.report = report
      if (report.previously_applied) {
        job.phase = 'completed'
        await checkpoint()
        return
      }
      const skip = report.preview.items.filter(item => item.state !== 'duplicate' && job.selected[item.line_id] === '').map(item => item.line_id)
      const skipped = new Set(skip)
      const selections = report.preview.items.flatMap(item => {
        if (item.state === 'duplicate' || skipped.has(item.line_id)) return []
        const resolved = job.rows[item.line_id]?.recordingId
        const selected = job.selected[item.line_id]
        const id = resolved || (item.candidates?.some(candidate => candidate.id === selected) ? selected : undefined)
        return id ? [{ line_id: item.line_id, recording_id: id }] : []
      })
      job.selected = Object.fromEntries([...selections.map(item => [item.line_id, item.recording_id]), ...skip.map(line => [line, ''])])
      if (!job.autoYandex && !selections.length && !report.preview.items.some(item => item.state === 'exact' && !skipped.has(item.line_id))) {
        job.phase = 'review'
        await checkpoint()
        return
      }
      job.confirmation = {
        preview_id: report.preview.id, operation_id: crypto.randomUUID(), playlist_id: job.playlistId,
        title: job.title.trim(), resolutions: selections, skip, also_like: job.alsoLike,
      }
      if (!await checkpoint() || !current()) return
    }
    try {
      const result = await confirmImport(job.confirmation)
      if (!current()) return
      job.result = result
      job.phase = 'completed'
      if (!await checkpoint()) return
      try {
        await publishLibrary()
      } catch {
        job.syncFailed = true
        await checkpoint()
      }
    } catch (reason) {
      if (!current()) return
      logFailure(job, 'confirm', reason)
      if (reason === 'IMPORT_PREVIEW_EXPIRED' || reason === 'IMPORT_PREVIEW_NOT_FOUND') job.confirmation = undefined
      throw reason
    }
  }

  function kick() {
    if (working || !available.value || storageFailed.value) return
    const job = [...jobs.value].reverse().find(item => item.phase === 'queued' || item.phase === 'confirming')
    if (!job) return
    working = true
    activeJobId.value = job.id
    const generation = epoch
    const confirming = job.phase === 'confirming'
    job.lastFailure = undefined
    logImport(job, 'job', 'STARTED')
    if (!confirming) job.phase = 'running'
    const current = () => generation === epoch && !storageFailed.value && (job.phase === 'running' || job.phase === 'confirming')
    void (async () => {
      try {
        if (!await checkpoint() || !current()) return
        if (confirming) await confirm(job, current)
        else await scan(job, current)
      } catch (reason) {
        if (current()) {
          if (!job.lastFailure) logFailure(job, confirming ? 'confirm' : activeStage.value ?? 'job', reason, activeLine.value ?? undefined)
          job.error = true
          job.phase = 'error'
          await checkpoint()
        }
      } finally {
        if (generation === epoch && storageFailed.value && ['queued', 'running', 'confirming'].includes(job.phase)) job.phase = 'paused'
        activeJobId.value = null
        activeLine.value = null
        activeArtist.value = null
        activeStage.value = null
        working = false
        kick()
      }
    })()
  }

  async function retryStorage() {
    if (!available.value) return setProfile(profile)
    storageFailed.value = false
    if (await checkpoint()) kick()
  }
  return { jobs, openId, openJob, activeLine, activeArtist, activeStage, activeJobId, loading, storageFailed, logDirectory, logFailed, available, setProfile, retryStorage, start, setTitle, setAlsoLike, select, pause, resume, retryYandex, choose, apply, remove }
}

const jobsKey: InjectionKey<ReturnType<typeof createImportJobs>> = Symbol('import-jobs')

export function provideImportJobs(publishLibrary?: () => Promise<void>) {
  const manager = createImportJobs(durableStorage, publishLibrary)
  provide(jobsKey, manager)
  return manager
}

export function useImportJobs() {
  const existing = inject(jobsKey, null)
  if (existing) return existing
  const manager = createImportJobs()
  provide(jobsKey, manager)
  return manager
}
