<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { DownloadItem } from '../../../shared/platform'
import type { DownloadStatus, QueuedDownload } from '../../../shared/platform/downloads'
import { ArrowDownToLine, CircleCheck, Link2, RotateCw, Trash2, X } from '@lucide/vue'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { cancelDownload } from '../../../shared/platform'
import { discardDownload, importDownloadFile, isStorageDownloadWaiting, retryDownload, startDownload } from '../../../shared/platform/downloads'
import { authorizeStorageMonochrome } from '../../../shared/platform/music'
import { notify, UiButton, UiIconButton, UiPanel } from '../../../shared/ui'
import { reasons } from '../model/downloadFailureReasons'
import { useDownloadHistory } from '../model/useDownloadHistory'
import { useProvidedDownloadInventory } from '../model/useDownloadInventory'
import { useDownloadPages } from '../model/useDownloadPages'
import DownloadArtworkPanel from './DownloadArtworkPanel.vue'
import DownloadPageControls from './DownloadPageControls.vue'
import DownloadRow from './DownloadRow.vue'
import DownloadTrackRow from './DownloadTrackRow.vue'
import DownloadWorkPanel from './DownloadWorkPanel.vue'
import ManualYoutubeDownloadDialog from './ManualYoutubeDownloadDialog.vue'
const props = defineProps<{ historyProfile: string; audioBusy: boolean; downloadBusy?: boolean; activeRecordingId?: string; playing?: boolean; albumQueue?: QueuedDownload[]; discardAlbum?: (id: string) => Promise<boolean>; canRetryYoutube?: (item: QueuedDownload) => boolean; retryYoutube?: (item: QueuedDownload, id: string, ignoreDuration: boolean) => boolean; collections?: { id: string; title: string; count: number; fetching: boolean }[] }>()
const emit = defineEmits<{ play: [item: DownloadItem]; remove: [item: DownloadItem]; retryAlbum: [id: string]; cancelCollection: [id: string] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const tabs = ['audio', 'lyrics', 'embeddings', 'artwork'] as const
const tab = ref<typeof tabs[number]>('audio')
function selectTab(name: typeof tabs[number]) {
  tab.value = name
}
const inventory = useProvidedDownloadInventory()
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
  const fileKeys = new Set(files.flatMap(trackKeys))
  const queuedKeys = new Set(queue.value.flatMap(row => trackKeys(row).map(key => JSON.stringify([key, row.source_key]))))
  const album = (props.albumQueue ?? []).filter(row => {
    const keys = trackKeys(row)
    return !keys.some(key => fileKeys.has(key)) && (row.phase !== 'syncing'
      || !keys.some(key => queuedKeys.has(JSON.stringify([key, row.source_key]))))
  })
  const suppressed = new Set([...fileKeys, ...album.flatMap(trackKeys)])
  return [...files, ...album, ...queue.value.filter(row => !row.source_key?.startsWith('local-file')
    && !trackKeys(row).some(key => suppressed.has(key)))]
})
const history = useDownloadHistory(() => props.historyProfile)
const visibleItems = computed(() => history.visibleSaved(items.value))
const pending = computed(() => history.visibleJobs(jobs.value).filter(item =>
  (!item.recording_id || item.error || !inventory.downloadedIds.value.has(item.recording_id))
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
const authorizing = ref(false)
const needsAuthorization = computed(() => visibleStatus.value?.error === 'EXTERNAL_PROVIDER_AUTHENTICATION_REQUIRED' || pending.value.some(item => item.error === 'EXTERNAL_PROVIDER_AUTHENTICATION_REQUIRED'))
async function authorize() {
  authorizing.value = true
  try { await authorizeStorageMonochrome(); notify.success(t('monochromeSessionShared')) }
  catch { notify.error(t('musicProviderAuthenticationRequired')) }
  finally { authorizing.value = false; if (!disposed) await inventory.refreshJobs() }
}
const canClearHistory = computed(() => listComplete.value && (visibleItems.value.length > 0 || failedCount.value > 0 || visibleStatus.value?.phase === 'canceled' || visibleStatus.value?.phase === 'failed'))
const retrying = ref<string>()
const discarding = ref<string>()
const manualTarget = ref<QueuedDownload>()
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
  if (item && props.albumQueue?.some(row => row.operation_id === item.operation_id)) {
    emit('retryAlbum', item.operation_id)
    return
  }
  const id = item?.operation_id ?? status.value?.recording_id
  if (!id || retrying.value) return
  retrying.value = id
  try {
    if (item) await retryDownload(item.operation_id)
    else await startDownload(id)
  } catch (reason) {
    if (!isStorageDownloadWaiting(reason)) notify.error(t('downloadListFailed'))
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
  const key = item && 'source_key' in item ? item.source_key?.split(':')[1] : undefined
  return key ? providers[key] : undefined
}
function attemptLabel(job: Pick<DownloadStatus, 'attempt'>) {
  const attempt = job.attempt
  if (attempt?.kind === 'storage_provider') return t('downloadStorageProviderAttempt', { source: t(`sources.names.${attempt.provider}`), stage: t(`downloadStorageStage_${attempt.stage}`) })
  const value = attempt?.kind === 'provider' ? t(`sources.names.${attempt.provider}`)
    : attempt ? t(`fileSource.delivery.${attempt.kind}`) : undefined
  return value ? t('fileSource.active', { source: value }) : undefined
}
function reason(code: string) {
  return reasons[code] ? t(reasons[code]) : t('downloadErrorCode', { code })
}
onScopeDispose(() => { disposed = true })
</script>

<template>
  <UiPanel id="downloads-panel" :class="$style.panel">
    <nav :class="$style.tabs" :aria-label="t('downloadsTitle')">
      <UiButton v-for="name in tabs" :id="`downloads-tab-${name}`" :key="name" variant="ghost" :class="$style.tab" :aria-pressed="tab === name" @click="selectTab(name)">
        {{ t(`downloadsTab_${name}`) }}
      </UiButton>
    </nav>
    <DownloadArtworkPanel v-if="tab === 'artwork'" :key="`${historyProfile}:artwork`" />
    <DownloadWorkPanel v-else-if="tab !== 'audio'" :key="`${historyProfile}:${tab}`" :kind="tab" :profile="historyProfile" :items="items" />
    <template v-else>
      <div v-if="error" :class="$style.notice" role="alert">
        <span>{{ t('downloadListFailed') }}</span>
        <UiButton variant="ghost" @click="refresh">
          {{ t('downloadsRefresh') }}
        </UiButton>
      </div>

      <div v-if="needsAuthorization" :class="$style.notice">
        <UiButton variant="ghost" :disabled="authorizing" @click="authorize">
          {{ t('monochromeAuthorize') }}
        </UiButton>
      </div>
      <div v-if="canClearHistory" :class="$style.toolbar">
        <UiButton id="clear-download-history" variant="ghost" @click="clearHistory">
          <Trash2 :size="17" aria-hidden="true" />
          {{ t('downloadsClearHistory') }}
        </UiButton>
      </div>

      <p v-if="loaded && savedPages.rows.value.some(item => availability(item.recording_id) === 'checking')" role="status">
        {{ t(error ? 'downloadsInventoryStale' : 'downloadsInventoryChecking') }}
      </p>

      <section v-if="collections?.length" id="download-collections-list" :class="$style.group" :aria-label="t('collectionDownloadManage')">
        <div v-for="collection in collectionsPages.rows.value" :key="collection.id" :class="$style['group-header']">
          <span>{{ collection.title }} · {{ t('collectionDownloadTasks', { count: collection.count }) }}</span>
          <UiButton variant="ghost" @click="emit('cancelCollection', collection.id)">
            {{ t('collectionDownloadCancel') }}
          </UiButton>
        </div>
        <DownloadPageControls
          :page="collectionsPages.page.value" :count="collectionsPages.count.value" controls="download-collections-list"
          :label="t('collectionDownloadManage')" @move="collectionsPages.move"
        />
      </section>

      <section v-if="pending.length || visibleStatus" aria-labelledby="download-queue-heading" :class="$style.group">
        <header :class="$style['group-header']">
          <ArrowDownToLine :size="19" aria-hidden="true" />
          <h2 id="download-queue-heading">
            {{ t('downloadsQueue') }}
          </h2>
          <span :class="$style.count">{{ pending.length + Number(!!visibleStatus) }}</span>
          <span v-if="failedCount" :class="$style['problem-count']">{{ t('downloadsErrorCount', { count: failedCount }) }}</span>
        </header>
        <ul id="download-queue-list" :class="$style.items">
          <li v-if="visibleStatus">
            <DownloadRow
              :title="statusTrack?.title ?? t('downloadsCurrent')" :artist="statusTrack?.artist" :album="statusTrack?.album"
              :artwork-key="statusTrack?.artwork_key" :recording-id="visibleStatus.recording_id" :duration-ms="statusTrack?.duration_ms"
              :status="t(`download_${visibleStatus.phase}`)" :tone="visibleStatus.error ? 'error' : 'active'" role="status"
            >
              <span v-if="attemptLabel(visibleStatus)">{{ attemptLabel(visibleStatus) }}</span>
              <span v-else-if="provider(statusTrack)">{{ t('fileSource.planned', { source: provider(statusTrack) }) }}</span>
              <span v-if="visibleStatus.bytes > 0">{{ t('downloadBytes', { size: size(visibleStatus.bytes) }) }}</span>
              <progress v-if="visibleStatus.phase === 'downloading'" :class="$style.progress" :aria-label="t('download_downloading')" />
              <template v-if="visibleStatus.error" #feedback>
                <span :class="$style.problem" :title="visibleStatus.error">{{ reason(visibleStatus.error) }}</span>
              </template>
              <template #actions>
                <UiIconButton
                  v-if="!visibleStatus.deferred && ['resolving', 'waiting', 'downloading', 'verifying'].includes(visibleStatus.phase)"
                  id="cancel-active-download" compact :label="t('downloadCancel')" @click="cancel"
                >
                  <X :size="17" aria-hidden="true" />
                </UiIconButton>
                <UiIconButton
                  v-if="visibleStatus.phase === 'failed'" compact :label="t('downloadRetry')"
                  :disabled="Boolean(retrying) || downloadBusy" @click="retry()"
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
              :tone="item.error ? 'error' : ['resolving', 'waiting', 'committing'].includes(item.phase) ? 'active' : undefined"
            >
              <span v-if="attemptLabel(item)">{{ attemptLabel(item) }}</span>
              <span v-else-if="provider(item)">{{ t('fileSource.planned', { source: provider(item) }) }}</span>
              <span v-if="item.progress_bytes && item.progress_bytes > 0">{{ t('downloadBytes', { size: size(item.progress_bytes) }) }}</span>
              <template v-if="item.error" #feedback>
                <span :class="$style.problem" :title="item.error">{{ reason(item.error) }}</span>
              </template>
              <template #actions>
                <UiIconButton v-if="item.phase === 'retry'" compact :label="t('downloadRetry')" :disabled="Boolean(retrying)" @click="retry(item)">
                  <RotateCw :size="17" aria-hidden="true" />
                </UiIconButton>
                <UiIconButton v-if="canManual(item)" compact :label="t(['DOWNLOAD_IDENTITY_MISMATCH', 'DOWNLOAD_SOURCE_REVIEW_REQUIRED'].includes(item.error ?? '') ? 'downloadReviewSources' : 'downloadManualSource')" @click="manualTarget = item">
                  <Link2 :size="17" aria-hidden="true" />
                </UiIconButton>
                <UiIconButton v-if="!['resolving', 'committing'].includes(item.phase)" compact :label="t('downloadDiscard')" :disabled="Boolean(discarding)" @click="discard(item)">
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
        <header :class="$style['group-header']">
          <CircleCheck :size="19" aria-hidden="true" />
          <h2 id="download-saved-heading">
            {{ t('downloadsSaved') }}
          </h2>
          <span v-if="listComplete" :class="$style.count">{{ visibleItems.length }}</span>
        </header>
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
    </template>
    <ManualYoutubeDownloadDialog v-if="manualTarget" :title="manualTarget.title" :item="manualTarget" :submit-source="submitManualSource" :submit-file="submitManualFile" @queued="reviewQueued" @close="manualTarget = undefined" />
  </UiPanel>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.panel {
  display: grid;
  gap: var(--space-md);
  container-type: inline-size;
}

.tabs {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-md);
  border-block-end: var(--border-width) solid var(--color-panel-border);
}

.tabs .tab {
  min-block-size: 2rem;
  padding: var(--space-xs) var(--space-xs);
  margin-block-end: calc(-1 * var(--border-width));
  border: 0;
  border-block-end: 2px solid transparent;
  border-radius: 0;
  background: transparent;
  box-shadow: none;
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
  @include type.text-weight(medium);
}

.tabs .tab:hover {
  background: transparent;
  color: var(--color-text-primary);
}

.tabs .tab[aria-pressed='true'] {
  border-block-end-color: var(--color-accent);
  color: var(--color-accent);

  @include type.text-weight(semibold);
}

.tabs .tab:focus-visible {
  outline: 2px solid var(--color-accent);
  outline-offset: 2px;
}

.toolbar {
  display: flex;
  justify-content: flex-end;
}

.group {
  min-inline-size: 0;
  padding: var(--space-sm);
  border: var(--border-width) solid var(--color-panel-border);
  border-radius: var(--radius-panel);
}

.group-header, .notice {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-sm);
}

.group-header {
  padding: var(--space-xs) var(--space-sm) var(--space-sm);
  color: var(--color-accent);
}

.group-header h2 {
  margin: 0;
  color: var(--color-text-primary);

  @include type.text-style(body);
  @include type.text-weight(extra-bold);
}

.count, .problem-count {
  padding: 0.125rem var(--space-sm);
  border-radius: var(--radius-pill);
  background: var(--color-field);
  color: var(--color-text-secondary);

  @include type.text-style(compact);
  @include type.text-tabular;
}

.problem-count, .problem {
  color: var(--color-error);
}

.problem {
  @include type.text-style(secondary);

  overflow-wrap: anywhere;
}

.items {
  display: grid;
  padding: 0;
  margin: 0;
  list-style: none;
}

.items li + li {
  border-block-start: var(--border-width) solid var(--color-panel-border);
}

.progress {
  inline-size: clamp(2.5rem, 11vw, 8rem);
  block-size: 0.35rem;
  accent-color: var(--color-accent);
}

.empty {
  display: grid;
  justify-items: center;
  gap: var(--space-sm);
  padding: var(--space-xl) var(--space-md);
  color: var(--color-text-secondary);

  @include type.text-align-center;
}

.empty p {
  margin: 0;
}

@media (width <= 38rem) {
  .panel, .group {
    padding: var(--space-sm);
  }
}
</style>
