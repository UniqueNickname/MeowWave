<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { DownloadItem } from '../../../shared/platform'
import type { DownloadStatus, QueuedDownload } from '../../../shared/platform/downloads'
import { ArrowDownToLine, AudioLines, Image, Link2, ListMusic, RotateCw, Trash2, X } from '@lucide/vue'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { cancelDownload } from '../../../shared/platform'
import { cancelAllDownloads, discardDownload, importDownloadFile, isPendingDownload, isStorageDownloadWaiting, retryDownload, startDownload } from '../../../shared/platform/downloads'
import { notify, UiButton, UiIconButton } from '../../../shared/ui'
import { reasons } from '../model/downloadFailureReasons'
import { useDownloadHistory } from '../model/useDownloadHistory'
import { useProvidedDownloadInventory } from '../model/useDownloadInventory'
import { useDownloadPages } from '../model/useDownloadPages'
import { useMonochromeChallengeRetry } from '../model/useStorageMonochromeChallenge'
import DownloadArtworkPanel from './DownloadArtworkPanel.vue'
import DownloadDashboardLayout from './DownloadDashboardLayout.vue'
import summary from './DownloadDashboardSummary.module.scss'
import DownloadPageControls from './DownloadPageControls.vue'
import DownloadRow from './DownloadRow.vue'
import DownloadTrackRow from './DownloadTrackRow.vue'
import DownloadWorkPanel from './DownloadWorkPanel.vue'
import ManualYoutubeDownloadDialog from './ManualYoutubeDownloadDialog.vue'
const props = defineProps<{ historyProfile: string; audioBusy: boolean; downloadBusy?: boolean; activeRecordingId?: string; playing?: boolean; albumQueue?: QueuedDownload[]; discardAlbum?: (id: string) => Promise<boolean>; cancelAlbumQueue?: () => Promise<void>; canRetryYoutube?: (item: QueuedDownload) => boolean; retryYoutube?: (item: QueuedDownload, id: string, ignoreDuration: boolean) => boolean; collections?: { id: string; title: string; count: number; fetching: boolean }[] }>()
const emit = defineEmits<{ play: [item: DownloadItem]; remove: [item: DownloadItem]; retryAlbum: [id: string]; cancelCollection: [id: string] }>()
const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const tabs = ['audio', 'lyrics', 'embeddings', 'artwork'] as const
const tabIcons = { audio: ArrowDownToLine, lyrics: ListMusic, embeddings: AudioLines, artwork: Image }
const artworkPanel = ref<InstanceType<typeof DownloadArtworkPanel>>()
const workPanel = ref<InstanceType<typeof DownloadWorkPanel>>()
const tab = ref<typeof tabs[number]>('audio')
function selectTab(name: typeof tabs[number]) {
  tab.value = name
}
const inventory = useProvidedDownloadInventory()
const retryMonochrome = useMonochromeChallengeRetry()
const { items, status, queuedDownloads: queue, loaded, listComplete, availability, error: inventoryError, jobsError } = inventory
const actionError = ref(false)
const error = computed(() => inventoryError.value || jobsError.value || actionError.value)
function trackKeys(row: QueuedDownload) {
  return [
    ...(row.recording_id ? [`recording:${row.recording_id}`] : []),
    ...(row.discovery_id ? [`discovery:${row.discovery_id}`] : []),
  ]
}
const jobs = computed(() => {
  const files = queue.value.filter(row => row.source_key?.startsWith('local-file'))
  const fileKeys = new Set(files.filter(isPendingDownload).flatMap(trackKeys))
  const failedVkKeys = new Set(files.filter(row => row.source_key === 'local-file:vk' && row.phase === 'retry').flatMap(trackKeys))
  const replacedFailure = (row: QueuedDownload) => row.phase === 'retry' && trackKeys(row).some(key => failedVkKeys.has(key))
  const nativePendingKeys = new Set(queue.value.filter(isPendingDownload).flatMap(trackKeys))
  const queuedKeys = new Set(queue.value.flatMap(row => trackKeys(row).map(key => JSON.stringify([key, row.source_key]))))
  const album = (props.albumQueue ?? []).filter(row => {
    const keys = trackKeys(row)
    return !replacedFailure(row) && !keys.some(key => fileKeys.has(key) || nativePendingKeys.has(key)) && (row.phase !== 'syncing'
      || !keys.some(key => queuedKeys.has(JSON.stringify([key, row.source_key]))))
  })
  const suppressed = new Set([...fileKeys, ...album.flatMap(trackKeys)])
  return [...files, ...album, ...queue.value.filter(row => !row.source_key?.startsWith('local-file')
    && !replacedFailure(row) && !trackKeys(row).some(key => suppressed.has(key)))]
})
const history = useDownloadHistory(() => props.historyProfile)
const visibleItems = computed(() => history.visibleSaved(items.value))
const pending = computed(() => history.visibleJobs(jobs.value).filter(item =>
  (!item.recording_id || item.error || item.source_key?.startsWith('local-file') || !inventory.downloadedIds.value.has(item.recording_id))
  && (!item.recording_id || item.recording_id !== status.value?.recording_id || status.value.deferred || ['failed', 'canceled', 'ready'].includes(status.value.phase))))
const statusTrack = computed(() => jobs.value.find(item => item.recording_id === status.value?.recording_id)
  ?? items.value.find(item => item.recording_id === status.value?.recording_id))
const visibleStatus = computed(() => {
  const job = history.visibleStatus(status.value)
  if (!job || job.phase === 'ready') return null
  if ((job.phase === 'failed' || job.deferred) && jobs.value.some(item => item.recording_id === job.recording_id)) return null
  if (job.phase === 'waiting' && (!job.attempt || job.attempt.kind === 'storage')) {
    const queued = queue.value.find(item => item.recording_id === job.recording_id && item.attempt?.kind === 'storage_provider')
    if (queued?.attempt?.kind === 'storage_provider') return { ...job, attempt: queued.attempt, bytes: job.bytes || queued.progress_bytes || 0 }
  }
  return job
})
const failedCount = computed(() => pending.value.filter(item => item.error).length + (visibleStatus.value?.error ? 1 : 0))
let disposed = false
const canClearHistory = computed(() => listComplete.value && (visibleItems.value.length > 0 || failedCount.value > 0 || visibleStatus.value?.phase === 'canceled' || visibleStatus.value?.phase === 'failed'))
const manualTarget = ref<QueuedDownload>()
const cancelingAll = ref(false)
const canCancelAll = computed(() => jobsError.value || jobs.value.length > 0 || Boolean(props.collections?.length)
  || Boolean(status.value && ['resolving', 'waiting', 'downloading', 'verifying'].includes(status.value.phase)))
async function cancelAll() {
  if (cancelingAll.value || !canCancelAll.value) return
  cancelingAll.value = true
  actionError.value = false
  const profile = props.historyProfile
  try {
    manualTarget.value = undefined
    if (props.cancelAlbumQueue) await props.cancelAlbumQueue()
    else await cancelAllDownloads()
    if (!disposed && profile === props.historyProfile) notify.success(t('downloadsCanceledAll'))
  } catch {
    if (!disposed && profile === props.historyProfile) notify.error(t('downloadsCancelAllFailed'))
  } finally {
    if (!disposed && profile === props.historyProfile) await inventory.refreshJobs()
    cancelingAll.value = false
  }
}
const retrying = ref<string>()
const discarding = ref<string>()
const manualStatus = computed<QueuedDownload | undefined>(() => visibleStatus.value?.phase === 'failed' ? {
  operation_id: `status:${visibleStatus.value.recording_id}`,
  recording_id: visibleStatus.value.recording_id,
  title: statusTrack.value?.title ?? t('downloadsCurrent'),
  phase: 'retry',
  error: visibleStatus.value.error,
  duration_ms: statusTrack.value?.duration_ms,
} : undefined)
watch(() => props.historyProfile, () => { manualTarget.value = undefined })
function liveManualTarget() {
  const target = manualTarget.value
  if (!target) return undefined
  return pending.value.find(row => row.operation_id === target.operation_id)
    ?? (manualStatus.value?.operation_id === target.operation_id ? manualStatus.value : undefined)
}
function canManual(item: QueuedDownload) {
  return item.phase === 'retry' && (item.source_key?.startsWith('local-file') || Boolean(item.discovery_id && item.error) || props.canRetryYoutube?.(item))
}
function submitManualSource(id: string, ignoreDuration: boolean) {
  const live = liveManualTarget()
  const accepted = Boolean(live && props.retryYoutube?.(live, id, ignoreDuration))
  if (accepted && live?.source_key?.startsWith('local-file')) void discardDownload(live.operation_id).catch(() => {})
  return accepted
}
async function submitManualFile(vkId?: string) {
  const live = liveManualTarget()
  if (!live || !canManual(live)) throw new Error('stale')
  const profile = props.historyProfile
  const operation = await importDownloadFile(live, vkId)
  if (!operation || profile !== props.historyProfile || disposed) return false
  acknowledge(live, operation, vkId ? 'local-file:vk' : 'local-file')
  return true
}
function acknowledge(live: QueuedDownload, operation: string, sourceKey: string) {
  inventory.acknowledge({ ...live, operation_id: operation, source_key: sourceKey, phase: 'queued', error: null })
  notify.success(t(sourceKey === 'local-file' ? 'downloadManualFileQueued' : 'downloadReviewQueued'))
}
function reviewQueued(operation: string) {
  if (manualTarget.value) acknowledge(manualTarget.value, operation, 'local-file:youtube')
  manualTarget.value = undefined
}
watch([items, jobs, status, listComplete, () => props.historyProfile], () => {
  if (listComplete.value) history.observe(items.value, jobs.value, status.value)
}, { immediate: true })
function clearHistory() {
  if (!history.clear(items.value, jobs.value, status.value)) notify.error(t('downloadsClearHistoryFailed'))
}
function refresh() {
  if (tab.value === 'artwork') return artworkPanel.value?.refresh()
  if (tab.value !== 'audio') return workPanel.value?.refresh()
  actionError.value = false
  return Promise.all([inventory.refresh(true), inventory.refreshJobs()])
}
const savedPages = useDownloadPages(visibleItems, inventory.savedPage)
inventory.priority(() => tab.value === 'audio' ? savedPages.rows.value.map(item => item.recording_id) : [])
const queuePages = useDownloadPages(pending, inventory.queuePage)
const collectionsPages = useDownloadPages(computed(() => props.collections ?? []), inventory.collectionsPage)
async function cancel() {
  if (!status.value) return
  try {
    await cancelDownload(status.value.recording_id)
    await inventory.refreshJobs()
  } catch {
    if (!disposed) actionError.value = true
  }
}
async function retry(item?: QueuedDownload) {
  const target = item ?? visibleStatus.value
  if (target?.error === 'MONOCHROME_AUTH_REQUIRED') {
    const key = target.recording_id ?? item?.operation_id
    if (key) retryMonochrome(key)
  }
  if (item && props.albumQueue?.some(row => row.operation_id === item.operation_id)) {
    emit('retryAlbum', item.operation_id)
    return
  }
  const id = item?.operation_id ?? status.value?.recording_id
  if (!id || retrying.value) return
  retrying.value = id
  const profile = props.historyProfile
  try {
    if (item) {
      if (await retryDownload(item.operation_id) && !disposed && profile === props.historyProfile)
        inventory.acknowledge({ ...item, phase: 'queued', error: null, attempt: undefined, progress_bytes: undefined }, false)
    } else await startDownload(id)
  } catch (error) {
    if (!disposed && profile === props.historyProfile && !isStorageDownloadWaiting(error)) {
      const code = error instanceof Error ? error.message : error
      notify.error(typeof code === 'string' && reasons[code] ? reason(code) : t('downloadRetryFailed'))
    }
  } finally {
    retrying.value = undefined
    await inventory.refreshJobs()
  }
}
async function discard(item?: QueuedDownload) {
  if (discarding.value) return
  if (!item) {
    if (status.value) history.dismissStatus(status.value)
    return
  }
  discarding.value = item.operation_id
  try {
    const local = props.albumQueue?.some(row => row.operation_id === item.operation_id)
    const removed = local ? await props.discardAlbum?.(item.operation_id) : await discardDownload(item.operation_id)
    if (!removed) notify.error(t('downloadDiscardFailed'))
  } catch {
    notify.error(t('downloadDiscardFailed'))
  } finally {
    discarding.value = undefined
    await inventory.refreshJobs()
  }
}
function size(bytes: number) {
  return (bytes / (1024 * 1024)).toFixed(1)
}
const providers: Record<string, string> = { youtube: 'YouTube', soundcloud: 'SoundCloud', hitmos_fm: 'Hitmos.fm', bandcamp: 'Bandcamp', netease: 'NetEase Cloud Music', flacora: 'Flacora', monochrome: 'Monochrome', khinsider: 'KHInsider', vk: 'VK Music' }
function provider(item?: QueuedDownload | DownloadItem) {
  if (item && 'source_key' in item && item.source_key === 'local-file:youtube') return 'YouTube'
  if (item && 'source_key' in item && item.source_key === 'local-file') return t('downloadManualFileSource')
  if (item && 'source_key' in item && item.source_key === 'storage') return t('fileSource.delivery.storage')
  const key = item && 'source_key' in item ? item.source_key?.split(':')[1] : undefined
  return key ? providers[key] : undefined
}
function sourceName(job: Pick<DownloadStatus, 'attempt'>, track?: QueuedDownload | DownloadItem) {
  const attempt = job.attempt
  if (attempt?.kind === 'storage_provider' || attempt?.kind === 'provider') return t(`sources.names.${attempt.provider}`)
  return attempt ? t(`fileSource.delivery.${attempt.kind}`) : provider(track)
}
function sourceDetail(job: Pick<DownloadStatus, 'attempt'>) {
  return job.attempt?.kind === 'storage_provider' ? t(`downloadStorageStage_${job.attempt.stage}`) : undefined
}
function attemptLabel(job: Pick<DownloadStatus, 'attempt'>) {
  const attempt = job.attempt
  if (attempt?.kind === 'storage_provider') return t('downloadStorageProviderAttempt', { source: t(`sources.names.${attempt.provider}`), stage: t(`downloadStorageStage_${attempt.stage}`) })
  const value = attempt?.kind === 'provider' ? t(`sources.names.${attempt.provider}`)
    : attempt ? t(`fileSource.delivery.${attempt.kind}`) : undefined
  return value ? t('fileSource.active', { source: value }) : undefined
}
const queueCount = computed(() => pending.value.filter(isPendingDownload).length +
  Number(Boolean(visibleStatus.value && !['failed', 'canceled'].includes(visibleStatus.value.phase))))
const displayedCount = computed(() => pending.value.length + Number(!!visibleStatus.value))
const savedCount = computed(() => listComplete.value
  ? items.value.length - (inventory.unavailable.value?.size ?? 0)
  : inventory.previewTotal.value)
const savedSpace = computed(() => {
  if (!listComplete.value) return undefined
  const sizes = new Map<string, number>()
  for (const item of items.value) {
    if (availability(item.recording_id) !== 'missing') sizes.set(item.content_id ?? item.recording_id, item.size_bytes)
  }
  const bytes = [...sizes.values()].reduce((total, size) => total + size, 0)
  const gib = bytes >= 1073741824
  const size = new Intl.NumberFormat(locale.value, { maximumFractionDigits: 2 }).format(bytes / (gib ? 1073741824 : 1048576))
  return t(gib ? 'downloadDashboardStorageBytes' : 'downloadBytes', { size })
})
const savedCountText = computed(() => savedCount.value == null ? '—' : new Intl.NumberFormat(locale.value).format(Math.max(0, savedCount.value)))
const activeSummary = computed(() => {
  const active = visibleStatus.value
  if (active && !['failed', 'canceled'].includes(active.phase)) return {
    title: statusTrack.value?.title ?? t('downloadsCurrent'), label: t(`download_${active.phase}`),
    source: sourceName(active, statusTrack.value), bytes: active.bytes,
    processing: active.phase === 'downloading' || active.attempt?.kind === 'storage_provider' && active.attempt.stage === 'downloading',
  }
  const job = pending.value.find(row => !row.error && row.attempt?.kind === 'storage_provider')
  if (job) return {
    title: job.title, label: sourceDetail(job), source: sourceName(job, job), bytes: job.progress_bytes,
    processing: job.attempt?.kind === 'storage_provider' && job.attempt.stage === 'downloading',
  }
  return undefined
})
const nextRetry = computed(() => pending.value.find(row => row.phase === 'retry'))
const canRetry = computed(() => !!nextRetry.value || visibleStatus.value?.phase === 'failed')
function reason(code: string, sourceKey?: string | null) {
  if (code === 'EXTERNAL_SOURCE_MISSING' && sourceKey === 'local-file:vk') return t('vkLinkUnavailable')
  return reasons[code] ? t(reasons[code]) : t('downloadErrorCode', { code })
}
onScopeDispose(() => { disposed = true })
</script>

<template>
  <section id="downloads-panel" :class="$style.panel" :aria-label="t(`downloadsTab_${tab}`)">
    <header :class="$style.header">
      <h1 id="workspace-heading" tabindex="-1">
        {{ t('downloadsTitle') }}
      </h1>
      <nav :class="$style.tabs" :aria-label="t('downloadsTitle')">
        <UiButton v-for="name in tabs" :id="`downloads-tab-${name}`" :key="name" variant="ghost" :class="$style.tab" :aria-pressed="tab === name" @click="selectTab(name)">
          <component :is="tabIcons[name]" :size="20" aria-hidden="true" />
          {{ t(`downloadsTab_${name}`) }}
        </UiButton>
      </nav>
      <UiButton variant="ghost" :class="$style.refresh" :aria-label="t('downloadsRefresh')" @click="refresh">
        <RotateCw :size="19" aria-hidden="true" />
        {{ t('downloadsRefresh') }}
      </UiButton>
    </header>
    <DownloadArtworkPanel v-if="tab === 'artwork'" :key="`${historyProfile}:artwork`" ref="artworkPanel" />
    <DownloadWorkPanel v-else-if="tab !== 'audio'" :key="`${historyProfile}:${tab}`" ref="workPanel" :kind="tab" :profile="historyProfile" :items="items" />
    <DownloadDashboardLayout
      v-else :title="t('downloadsQueue')" :caption="t('downloadDashboardTasks', { count: displayedCount })"
      :column-names="[t('downloadDashboardTrack'), t('downloadDashboardSource'), t('downloadDashboardState')]"
      :summary-title="t('downloadDashboardOnDevice')"
    >
      <div v-if="error" :class="$style.notice" role="alert">
        {{ t('downloadListFailed') }}
      </div>
      <p v-if="loaded && savedPages.rows.value.some(item => availability(item.recording_id) === 'checking')" role="status" :class="$style.notice">
        {{ t(error ? 'downloadsInventoryStale' : 'downloadsInventoryChecking') }}
      </p>

      <section v-if="collections?.length" id="download-collections-list" :class="$style.group" :aria-label="t('collectionDownloadManage')">
        <div v-for="collection in collectionsPages.rows.value" :key="collection.id" :class="$style['group-header']">
          <span>{{ collection.title }} · {{ t('collectionDownloadTasks', { count: collection.count }) }}</span>
          <UiButton variant="ghost" :disabled="cancelingAll" @click="emit('cancelCollection', collection.id)">
            {{ t('collectionDownloadCancel') }}
          </UiButton>
        </div>
        <DownloadPageControls
          :page="collectionsPages.page.value" :count="collectionsPages.count.value" controls="download-collections-list"
          :label="t('collectionDownloadManage')" @move="collectionsPages.move"
        />
      </section>

      <section v-if="pending.length || visibleStatus" aria-labelledby="download-queue-heading" :class="$style.group">
        <h2 id="download-queue-heading" :class="$style['visually-hidden']">
          {{ t('downloadsQueue') }}
        </h2>
        <ul id="download-queue-list" :class="$style.items">
          <li v-if="visibleStatus">
            <DownloadRow
              :title="statusTrack?.title ?? t('downloadsCurrent')" :artist="statusTrack?.artist" :album="statusTrack?.album"
              :artwork-key="statusTrack?.artwork_key" :recording-id="visibleStatus.recording_id" :duration-ms="statusTrack?.duration_ms"
              :source="sourceName(visibleStatus, statusTrack)" :source-description="attemptLabel(visibleStatus) ?? (provider(statusTrack) ? t('fileSource.planned', { source: provider(statusTrack) }) : undefined)" :source-detail="sourceDetail(visibleStatus)"
              :status="t(`download_${visibleStatus.phase}`)" :tone="visibleStatus.error ? 'error' : 'active'" role="status"
            >
              <span v-if="visibleStatus.bytes > 0">{{ t('downloadBytes', { size: size(visibleStatus.bytes) }) }}</span>
              <progress v-if="visibleStatus.phase === 'downloading'" :class="[summary.progress, $style.progress]" :aria-label="t('download_downloading')" />
              <template v-if="visibleStatus.error" #feedback>
                <span :class="$style.problem" :title="visibleStatus.error">{{ reason(visibleStatus.error) }}</span>
              </template>
              <template #actions>
                <UiIconButton
                  v-if="!visibleStatus.deferred && ['resolving', 'waiting', 'downloading', 'verifying'].includes(visibleStatus.phase)"
                  id="cancel-active-download" compact :disabled="cancelingAll" :label="t('downloadCancel')" @click="cancel"
                >
                  <X :size="17" aria-hidden="true" />
                </UiIconButton>
                <UiIconButton
                  v-if="visibleStatus.phase === 'failed'" compact :label="t('downloadRetry')"
                  :disabled="cancelingAll || Boolean(retrying) || downloadBusy" @click="retry()"
                >
                  <RotateCw :size="17" aria-hidden="true" />
                </UiIconButton>
                <UiIconButton v-if="manualStatus && canManual(manualStatus)" compact :label="t(['DOWNLOAD_IDENTITY_MISMATCH', 'DOWNLOAD_SOURCE_REVIEW_REQUIRED'].includes(manualStatus.error ?? '') ? 'downloadReviewSources' : 'downloadManualSource')" @click="manualTarget = manualStatus">
                  <Link2 :size="17" aria-hidden="true" />
                </UiIconButton>
                <UiIconButton v-if="visibleStatus.phase === 'failed' || visibleStatus.phase === 'canceled'" compact :label="t('downloadDiscard')" @click="discard()">
                  <Trash2 :size="17" aria-hidden="true" />
                </UiIconButton>
              </template>
            </DownloadRow>
          </li>
          <li v-for="item in queuePages.rows.value" :key="item.operation_id">
            <DownloadRow
              :title="item.title" :artist="item.artist" :album="item.album"
              :artwork-key="item.artwork_key" :recording-id="item.recording_id" :duration-ms="item.duration_ms" :status="t(`download_${item.phase}`)"
              :source="sourceName(item, item)" :source-description="attemptLabel(item) ?? (provider(item) ? t('fileSource.planned', { source: provider(item) }) : undefined)" :source-detail="sourceDetail(item)"
              :tone="item.error ? 'error' : ['resolving', 'waiting', 'committing'].includes(item.phase) ? 'active' : undefined"
            >
              <span v-if="item.progress_bytes && item.progress_bytes > 0">{{ t('downloadBytes', { size: size(item.progress_bytes) }) }}</span>
              <template v-if="item.error" #feedback>
                <span :class="$style.problem" :title="item.error">{{ reason(item.error, item.source_key) }}</span>
              </template>
              <template #actions>
                <UiIconButton v-if="item.phase === 'retry'" compact :label="t('downloadRetry')" :disabled="cancelingAll || Boolean(retrying)" @click="retry(item)">
                  <RotateCw :size="17" aria-hidden="true" />
                </UiIconButton>
                <UiIconButton v-if="canManual(item)" compact :label="t(['DOWNLOAD_IDENTITY_MISMATCH', 'DOWNLOAD_SOURCE_REVIEW_REQUIRED'].includes(item.error ?? '') ? 'downloadReviewSources' : 'downloadManualSource')" @click="manualTarget = item">
                  <Link2 :size="17" aria-hidden="true" />
                </UiIconButton>
                <UiIconButton v-if="!['resolving', 'committing'].includes(item.phase)" compact :label="t('downloadDiscard')" :disabled="cancelingAll || Boolean(discarding)" @click="discard(item)">
                  <Trash2 :size="17" aria-hidden="true" />
                </UiIconButton>
              </template>
            </DownloadRow>
          </li>
        </ul>
        <DownloadPageControls
          :page="queuePages.page.value" :count="queuePages.count.value" controls="download-queue-list"
          :label="t('downloadsQueue')" @move="queuePages.move"
        />
      </section>

      <section v-if="visibleItems.length" aria-labelledby="download-saved-heading" :class="$style.group">
        <h2 id="download-saved-heading" :class="$style['visually-hidden']">
          {{ t('downloadsSaved') }}
        </h2>
        <ul id="download-saved-list" :class="$style.items">
          <li v-for="item in savedPages.rows.value" :key="item.recording_id">
            <DownloadTrackRow
              :item="item" :active="activeRecordingId === item.recording_id" :playing="playing"
              :audio-busy="audioBusy" :download-busy="downloadBusy" :availability="availability(item.recording_id)" @play="emit('play', item)" @remove="emit('remove', item)"
            />
          </li>
        </ul>
        <DownloadPageControls
          :page="savedPages.page.value" :count="savedPages.count.value" controls="download-saved-list"
          :label="t('downloadsSaved')" @move="savedPages.move"
        />
      </section>

      <div v-if="!error && !visibleItems.length && !pending.length && !visibleStatus && !collections?.length" :class="$style.empty">
        <ArrowDownToLine :size="29" aria-hidden="true" />
        <p>{{ t(loaded && listComplete ? 'downloadsHistoryEmpty' : 'downloadsLoading') }}</p>
      </div>
      <template #summary>
        <div :class="summary.section">
          <span :class="summary.label">{{ t('downloadDashboardDownloaded') }}</span>
          <div :class="summary.headline">
            <strong>{{ savedCountText }}</strong>
            <span v-if="savedSpace != null">{{ savedSpace }}</span>
          </div>
          <small v-if="!inventory.checked.value">{{ t('downloadDashboardRegistry') }}</small>
        </div>
        <div :class="[summary.section, summary.metrics]">
          <div><span>{{ t('downloadDashboardQueued') }}</span><strong>{{ queueCount }}</strong></div>
          <div><span>{{ t('downloadDashboardErrors') }}</span><strong :class="failedCount > 0 ? summary.error : undefined">{{ failedCount }}</strong></div>
        </div>
        <div :class="summary.section">
          <h3>{{ t('downloadsCurrent') }}</h3>
          <template v-if="activeSummary">
            <strong>{{ activeSummary.title }}</strong>
            <progress v-if="activeSummary.processing" :class="[summary.progress, summary.iris]" :aria-label="t('download_downloading')" />
            <div :class="summary['info-row']">
              <span :class="summary.detail">{{ activeSummary.label }}</span>
              <span v-if="activeSummary.bytes" :class="summary.accent">{{ t('downloadBytes', { size: size(activeSummary.bytes) }) }}</span>
            </div>
            <span v-if="activeSummary.source" :class="summary.detail">{{ activeSummary.source }}</span>
          </template>
          <span v-else :class="summary.detail">{{ t('downloadDashboardNoActive') }}</span>
          <div v-if="canRetry || canClearHistory || canCancelAll || cancelingAll" :class="summary.actions">
            <UiButton v-if="canCancelAll || cancelingAll" id="cancel-all-downloads" variant="ghost" :disabled="cancelingAll || Boolean(retrying) || Boolean(discarding)" @click="cancelAll">
              <X :size="19" aria-hidden="true" />
              {{ t(cancelingAll ? 'downloadsCancelingAll' : 'downloadsCancelAll') }}
            </UiButton>
            <UiButton v-if="canRetry" variant="primary" :title="nextRetry?.title ?? statusTrack?.title" :disabled="cancelingAll || Boolean(retrying) || (!nextRetry && downloadBusy)" @click="retry(nextRetry)">
              <RotateCw :size="19" aria-hidden="true" />
              {{ t('downloadRetry') }}
            </UiButton>
            <UiButton v-if="canClearHistory" id="clear-download-history" variant="ghost" @click="clearHistory">
              <Trash2 :size="17" aria-hidden="true" />
              {{ t('downloadsClearHistory') }}
            </UiButton>
          </div>
        </div>
      </template>
    </DownloadDashboardLayout>
    <ManualYoutubeDownloadDialog v-if="manualTarget" :title="manualTarget.title" :item="manualTarget" :submit-source="submitManualSource" :submit-file="submitManualFile" @queued="reviewQueued" @close="manualTarget = undefined" />
  </section>
</template>

<style module lang="scss" src="./DownloadsPanel.module.scss" />
