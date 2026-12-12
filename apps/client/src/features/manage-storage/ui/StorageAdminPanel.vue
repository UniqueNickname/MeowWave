<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { StorageDeleteCandidate, StorageOverview, StoragePairing, StoragePolicy } from '../../../shared/platform'
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import {
  clearStorageHistory, createStoragePairing, deleteStorageObject, readStorageOverview,
  requiresProfileRefresh, retryStorageJob, revokeStorageNode, updateStoragePolicy,
} from '../../../shared/platform'
import { notify, UiButton, UiField, UiPanel, UiSwitch } from '../../../shared/ui'

const emit = defineEmits<{ expired: [] }>()
const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const overview = ref<StorageOverview>()
const denied = ref(false)
const busy = ref(false)
const error = ref<keyof Messages>()
const budget = ref('')
const concurrency = ref('')
const enabled = ref(false)
const revokeId = ref('')
const showHistory = ref(false)
const nodeId = ref('')
const endpoint = ref('')
const pairing = ref<StoragePairing>()
const selectedRemoval = ref<StorageDeleteCandidate>()
const removalConfirmation = ref('')
let disposed = false
let pairingTimer: ReturnType<typeof setTimeout> | undefined

const counts = computed(() => {
  const queue = overview.value?.queue.counts
  if (!queue) return []
  return [
    { label: 'storageQueued', count: queue.queued },
    { label: 'storageRunning', count: queue.running },
    { label: 'storageRetry', count: queue.retry },
    { label: 'storageFailed', count: queue.failed },
    { label: 'storageCompleted', count: queue.completed },
    { label: 'storageCancelled', count: queue.cancelled },
  ] as const
})
const canClearHistory = computed(() => {
  const queue = overview.value?.queue
  return !!queue && (queue.counts.failed + queue.counts.completed + queue.counts.cancelled > 0
    || queue.batches.some(batch => batch.active_jobs === 0))
})
const canSave = computed(() => {
  const bytes = Number(budget.value) * 1e9
  const jobs = Number(concurrency.value)
  return Number.isSafeInteger(bytes) && bytes > 0 && Number.isInteger(jobs) && jobs >= 1 && jobs <= 16
})
const dirty = computed(() => {
  const policy = overview.value?.policy
  return !!policy && (enabled.value !== policy.auto_fill_enabled
    || Number(budget.value) * 1e9 !== policy.disk_budget_bytes
    || Number(concurrency.value) !== policy.max_concurrent_jobs)
})
const inventory = computed(() => overview.value?.queue.inventory ?? [])
const stored = computed(() => inventory.value.reduce((sum, item) => sum + item.ready_bytes, 0))
const verified = computed(() => inventory.value.reduce((sum, item) => sum + item.ready, 0))
const online = computed(() => overview.value?.nodes.items.filter(node => node.enabled && node.online).length ?? 0)
const activeJobs = computed(() => {
  const queue = overview.value?.queue.counts
  return queue ? queue.queued + queue.running + queue.retry : 0
})
const visibleJobs = computed(() => (overview.value?.queue.items ?? []).filter(job =>
  showHistory.value || !['completed', 'cancelled'].includes(job.status)))
const nodeIdPattern = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i
const canPair = computed(() => nodeIdPattern.test(nodeId.value.trim()) && !!endpoint.value.trim())
const numberFormat = computed(() => new Intl.NumberFormat(locale.value, { maximumFractionDigits: 1 }))
const dateFormat = computed(() => new Intl.DateTimeFormat(locale.value, { dateStyle: 'short', timeStyle: 'short' }))

function applyPolicy(policy: StoragePolicy) {
  enabled.value = policy.auto_fill_enabled
  budget.value = String(policy.disk_budget_bytes / 1e9)
  concurrency.value = String(policy.max_concurrent_jobs)
}

async function load() {
  const next = await readStorageOverview()
  if (disposed) return
  if (!next) {
    denied.value = true
    overview.value = undefined
    clearPairing()
    return
  }
  overview.value = next
  clearRemoval()
  revokeId.value = ''
  applyPolicy(next.policy)
}

function fail(reason: unknown) {
  if (disposed) return
  if (requiresProfileRefresh(reason)) emit('expired')
  else if (reason === 'AUTH_FORBIDDEN') {
    denied.value = true
    overview.value = undefined
    clearPairing()
  } else {
    const message = reason === 'SYNC_CONFLICT' ? 'storageConflict' : 'storageActionFailed'
    if (overview.value) notify.error(t(message))
    else error.value = message
  }
}

async function action(operation: () => Promise<unknown>, reload = true) {
  if (busy.value || disposed) return
  busy.value = true
  error.value = undefined
  try {
    await operation()
    if (reload) await load()
  } catch (reason) {
    fail(reason)
  } finally {
    if (!disposed) busy.value = false
  }
}

function refresh() {
  return action(load, false)
}

function saveLimits() {
  if (!overview.value || !canSave.value || !dirty.value) return
  const policy = {
    ...overview.value.policy,
    auto_fill_enabled: enabled.value,
    disk_budget_bytes: Number(budget.value) * 1e9,
    max_concurrent_jobs: Number(concurrency.value),
  }
  return action(async () => {
    await updateStoragePolicy(policy)
    if (!disposed) notify.success(t('storagePolicySaved'))
  })
}

function clearPairing() {
  clearTimeout(pairingTimer)
  pairing.value = undefined
}

function pair() {
  if (!canPair.value) return
  clearPairing()
  return action(async () => {
    const result = await createStoragePairing(nodeId.value.trim(), endpoint.value.trim())
    if (disposed) return
    pairing.value = result
    pairingTimer = setTimeout(clearPairing, Math.max(0, result.expires_at_ms - Date.now()))
  }, false)
}

function clearRemoval() {
  selectedRemoval.value = undefined
  removalConfirmation.value = ''
}

function chooseRemoval(item: StorageDeleteCandidate) {
  selectedRemoval.value = item
  removalConfirmation.value = ''
}

function confirmRemoval() {
  const item = selectedRemoval.value
  if (!item || removalConfirmation.value !== item.object_key) return
  return action(async () => {
    await deleteStorageObject(item)
    clearRemoval()
    if (!disposed) notify.success(t('storageRemovalSuccess'))
  })
}

function size(bytes: number | null) {
  if (bytes === null) return t('storageUnknownSize')
  if (bytes >= 1e9) return t('storageGb', { size: numberFormat.value.format(bytes / 1e9) })
  if (bytes >= 1e6) return t('storageMb', { size: numberFormat.value.format(bytes / 1e6) })
  if (bytes >= 1e3) return t('storageKb', { size: numberFormat.value.format(bytes / 1e3) })
  return t('storageBytes', { size: numberFormat.value.format(bytes) })
}

function nodeName(id: string) {
  return overview.value?.nodes.items.find(node => node.id === id)?.endpoint || t('storageNodeUnknown')
}

function fileKind(kind?: string) {
  if (kind === 'mixed') return t('storageMixed')
  if (kind === 'audio' || kind === 'artwork') return jobKind(kind)
  return t('storageFile')
}

function jobStatus(status: string) {
  switch (status) {
    case 'queued': return t('storageQueued')
    case 'running': return t('storageRunning')
    case 'retry': return t('storageRetry')
    case 'failed': return t('storageFailed')
    case 'completed': return t('storageCompleted')
    case 'cancelled': return t('storageCancelled')
    default: return status
  }
}

function jobKind(kind: string) {
  switch (kind) {
    case 'resolve': return t('storageResolve')
    case 'audio': return t('storageAudio')
    case 'artwork': return t('storageArtwork')
    default: return kind
  }
}

onMounted(refresh)
onUnmounted(() => {
  disposed = true
  clearPairing()
})
</script>

<template>
  <p v-if="denied" role="alert" :class="$style.error">
    {{ t('storageAccessDenied') }}
  </p>
  <section v-else :class="$style.storage" :aria-label="t('storageHeading')" :aria-busy="busy">
    <div :class="$style.row">
      <div :class="$style.copy">
        <h2>{{ t('storageHeading') }}</h2>
        <p :class="$style.muted">{{ t('storageDescription') }}</p>
      </div>
      <UiButton :disabled="busy || dirty" @click="refresh">{{ t('storageRefresh') }}</UiButton>
    </div>
    <p v-if="error" role="alert" :class="$style.error">{{ t(error) }}</p>
    <p v-if="busy && !overview" role="status" :class="$style.muted">{{ t('storageLoading') }}</p>
    <template v-if="overview">
      <UiPanel :class="$style.group">
        <h3>{{ t('storageOverview') }}</h3>
        <div :class="$style.stats">
          <div :class="$style.stat">
            <strong>{{ size(stored) }}</strong>
            <span>{{ t('storageRegisteredUsage') }}</span>
          </div>
          <div :class="$style.stat">
            <strong>{{ verified }}</strong>
            <span>{{ t('storageStored') }}</span>
          </div>
          <div :class="$style.stat">
            <strong>{{ online }} / {{ overview.nodes.items.filter(node => node.enabled).length }}</strong>
            <span>{{ t('storageAvailableNodes') }}</span>
          </div>
          <div :class="$style.stat">
            <strong>{{ activeJobs }}</strong>
            <span>{{ t('storageActiveJobs') }}</span>
          </div>
        </div>
        <p v-if="!online" :class="$style.muted">{{ t('storageNoConnected') }}</p>
        <p v-if="overview.queue.counts.failed" :class="$style.error">{{ t('storageFailedHint') }}</p>
      </UiPanel>

      <UiPanel :class="$style.group">
        <h3>{{ t('storagePolicyHeading') }}</h3>
        <form :class="$style.group" @submit.prevent="saveLimits">
          <div :class="$style.row">
            <div :class="$style.copy">
              <strong>{{ t('storageAutoFill') }}</strong>
              <p :class="$style.muted">{{ t('storageAutoFillHint') }}</p>
            </div>
            <UiSwitch id="storage-auto-fill" v-model="enabled" :label="t('storageAutoFill')" :disabled="busy" />
          </div>
          <div :class="$style.fields">
            <div :class="$style.copy">
              <UiField id="storage-budget" v-model="budget" :label="t('storageBudget')" :disabled="busy" />
              <p :class="$style.muted">{{ t('storageBudgetHint') }}</p>
            </div>
            <div :class="$style.copy">
              <UiField id="storage-concurrency" v-model="concurrency" :label="t('storageConcurrency')" :disabled="busy" />
              <p :class="$style.muted">{{ t('storageConcurrencyHint') }}</p>
            </div>
          </div>
          <div v-if="dirty" :class="$style.actions">
            <UiButton variant="ghost" :disabled="busy" @click="applyPolicy(overview.policy)">{{ t('storageDeleteCancel') }}</UiButton>
            <UiButton variant="primary" type="submit" :disabled="busy || !canSave">{{ t('storageSave') }}</UiButton>
          </div>
        </form>
      </UiPanel>

      <UiPanel :class="$style.group">
        <h3>{{ t('storageNodes') }}</h3>
        <p :class="$style.muted">{{ t('storageNodesHint') }}</p>
        <p v-if="!overview.nodes.items.length" :class="$style.muted">{{ t('storageNoNodes') }}</p>
        <ul v-else :class="$style.items">
          <li v-for="node in overview.nodes.items" :key="node.id">
            <div :class="$style.row">
              <strong :class="$style.copy">{{ node.endpoint }}</strong>
              <span :class="[$style.status, node.enabled && node.online && $style.online]">
                {{ t(node.enabled ? (node.online ? 'storageOnline' : 'storageOffline') : 'storageRevoked') }}
              </span>
            </div>
            <template v-if="node.disk_free_bytes !== null && node.disk_total_bytes !== null">
              <p :class="$style.muted">{{ t('storageDisk', { free: numberFormat.format(node.disk_free_bytes / 1e9), total: numberFormat.format(node.disk_total_bytes / 1e9) }) }}</p>
              <progress v-if="node.disk_total_bytes > 0" :class="$style.progress" :value="node.disk_total_bytes - node.disk_free_bytes" :max="node.disk_total_bytes" :aria-label="t('storageDisk', { free: numberFormat.format(node.disk_free_bytes / 1e9), total: numberFormat.format(node.disk_total_bytes / 1e9) })" />
            </template>
            <div v-for="item in inventory.filter(item => item.node_id === node.id)" :key="item.node_id" :class="$style.copy">
              <p>{{ t('storageReadyFiles', { count: item.ready }) }} · {{ size(item.ready_bytes) }}</p>
              <p v-if="item.pending || item.missing || item.corrupt" :class="$style.muted">
                {{ t('storageInventoryProblems', item) }}
              </p>
              <p v-else :class="$style.muted">{{ t('storageHealthy') }}</p>
            </div>
            <details :class="$style.details">
              <summary>{{ t('storageTechnical') }}</summary>
              <code>{{ node.id }}</code>
              <div v-if="node.enabled" :class="$style.actions">
                <UiButton v-if="revokeId !== node.id" variant="ghost" :disabled="busy || dirty" @click="revokeId = node.id">{{ t('storageRevoke') }}</UiButton>
                <template v-else>
                  <p :class="$style.error">{{ t('storageRevokeConfirm') }}</p>
                  <UiButton variant="ghost" :disabled="busy" @click="revokeId = ''">{{ t('storageRevokeCancel') }}</UiButton>
                  <UiButton :disabled="busy || dirty" @click="action(() => revokeStorageNode(node.id))">{{ t('storageRevoke') }}</UiButton>
                </template>
              </div>
            </details>
          </li>
        </ul>
        <details :class="$style.details">
          <summary>{{ t('storagePairHeading') }}</summary>
          <p :class="$style.muted">{{ t('storagePairHelp') }}</p>
          <form :class="$style.group" @submit.prevent="pair">
            <UiField id="storage-node-id" v-model="nodeId" :label="t('storageNodeId')" :disabled="busy" :max-length="36" />
            <UiField id="storage-endpoint" v-model="endpoint" :label="t('storageEndpoint')" type="url" :disabled="busy" :max-length="2048" />
            <UiButton type="submit" :disabled="busy || !canPair">{{ t('storageCreatePairing') }}</UiButton>
          </form>
          <div v-if="pairing" :class="$style.group" role="status">
            <span>{{ t('storagePairingExpires', { time: dateFormat.format(pairing.expires_at_ms) }) }}</span>
            <code>{{ pairing.token }}</code>
            <UiButton variant="ghost" @click="clearPairing">{{ t('storageHideToken') }}</UiButton>
          </div>
        </details>
      </UiPanel>

      <UiPanel :class="$style.group">
        <h3>{{ t('storageActivity') }}</h3>
        <p :class="$style.muted">{{ t('storageQueueHelp') }}</p>
        <div :class="$style.stats">
          <div v-for="item in counts" :key="item.label" :class="$style.stat">
            <strong>{{ item.count }}</strong>
            <span>{{ t(item.label) }}</span>
          </div>
        </div>
        <details :class="$style.details">
          <summary>{{ t('storageHistory') }}</summary>
          <p :class="$style.muted">{{ t('storageRecentJobs') }}</p>
          <div :class="$style.row">
            <UiButton variant="ghost" @click="showHistory = !showHistory">{{ t(showHistory ? 'storageFilterActive' : 'storageFilterAll') }}</UiButton>
            <UiButton variant="ghost" :disabled="busy || dirty || !canClearHistory" @click="action(clearStorageHistory)">{{ t('storageClearHistory') }}</UiButton>
          </div>
          <p :class="$style.muted">{{ t('storageClearHistoryHint') }}</p>
          <p v-if="!visibleJobs.length" :class="$style.muted">{{ t('storageNoJobs') }}</p>
          <ul v-else :class="$style.items">
            <li v-for="job in visibleJobs" :key="job.id">
              <div :class="$style.row">
                <strong :class="$style.copy">{{ job.title || t('storageUnknownTarget') }}</strong>
                <span :class="$style.status">{{ jobStatus(job.status) }}</span>
              </div>
              <p :class="$style.muted">{{ jobKind(job.kind) }} · {{ t('storageAttempts', { count: job.attempt }) }}</p>
              <div v-if="job.status === 'failed'" :class="$style.actions">
                <UiButton variant="ghost" :disabled="busy || dirty" @click="action(() => retryStorageJob(job.id))">{{ t('storageRetryJob') }}</UiButton>
              </div>
              <details :class="$style.details">
                <summary>{{ t('storageTechnical') }}</summary>
                <code>{{ job.recording_id || job.release_id }}</code>
                <code v-if="job.error_code">{{ job.error_code }}</code>
              </details>
            </li>
          </ul>
        </details>
      </UiPanel>

      <UiPanel :class="$style.group">
        <h3>{{ t('storageDeleteHeading') }}</h3>
        <p :class="$style.muted">{{ t('storageDeleteHelp') }}</p>
        <p v-if="!overview.queue.deletion_candidates?.length" :class="$style.muted">{{ t('storageNoDeleteCandidates') }}</p>
        <details v-else :class="$style.details">
          <summary>{{ t('storageShowFiles') }}</summary>
          <ul :class="$style.items">
            <li v-for="item in overview.queue.deletion_candidates" :key="item.node_id + item.object_key">
              <div :class="$style.row">
                <div :class="$style.copy">
                  <strong>{{ item.title || t('storageUnknownFile') }}</strong>
                  <span :class="$style.muted">{{ fileKind(item.media_kind) }} · {{ nodeName(item.node_id) }}</span>
                  <span v-if="item.status === 'corrupt'" :class="$style.error">{{ t('storageDamaged') }}</span>
                </div>
                <strong>{{ size(item.size_bytes) }}</strong>
                <UiButton variant="ghost" :disabled="busy || dirty" @click="chooseRemoval(item)">{{ t('storageDeleteChoose') }}</UiButton>
              </div>
              <p :class="$style.muted">{{ t('storageDeleteDetails', { count: item.references }) }}</p>
              <details :class="$style.details">
                <summary>{{ t('storageTechnical') }}</summary>
                <code>{{ item.object_key }}</code>
                <code>{{ item.node_id }}</code>
              </details>
              <form v-if="selectedRemoval?.object_key === item.object_key && selectedRemoval.node_id === item.node_id" :class="$style.confirmation" @submit.prevent="confirmRemoval">
                <strong>{{ t('storageDeleteTarget') }}: {{ item.title || t('storageUnknownFile') }}</strong>
                <p>{{ t('storageDeleteWarning') }}</p>
                <p v-if="item.references > 1">{{ t('storageOtherReferences', { count: item.references }) }}</p>
                <code>{{ item.object_key }}</code>
                <UiField id="storage-delete-confirm" v-model="removalConfirmation" :label="t('storageDeleteConfirm')" :max-length="64" :disabled="busy" />
                <div :class="$style.actions">
                  <UiButton variant="ghost" :disabled="busy" @click="clearRemoval">{{ t('storageDeleteCancel') }}</UiButton>
                  <UiButton type="submit" :disabled="busy || dirty || removalConfirmation !== item.object_key">{{ t('storageDeleteSubmit') }}</UiButton>
                </div>
              </form>
            </li>
          </ul>
        </details>
      </UiPanel>
    </template>
  </section>
</template>

<style module lang="scss">
.storage, .group, .copy, .details, .confirmation {
  display: grid;
  gap: var(--space-sm);
  min-inline-size: 0;
}

.storage {
  gap: var(--space-md);
}

.storage h2, .storage h3, .storage p {
  margin: 0;
}

.storage h3 {
  font-size: 1.125rem;
}

.row, .actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-sm);
}

.row > .copy {
  flex: 1;
  min-inline-size: min(100%, 12rem);
}

.actions {
  justify-content: flex-end;
}

.stats, .fields {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 10rem), 1fr));
  gap: var(--space-sm);
}

.stat, .items li {
  display: grid;
  gap: var(--space-xs);
  padding: var(--space-md);
  border-radius: var(--radius-control);
  background: var(--color-elevated);
  overflow-wrap: anywhere;
}

.stat strong {
  font-size: 1.375rem;
}

.stat span, .muted, .details code {
  color: var(--color-text-secondary);
  font-size: 0.875rem;
}

.items {
  display: grid;
  gap: var(--space-sm);
  padding: 0;
  margin: 0;
  list-style: none;
}

.status {
  padding: var(--space-xs) var(--space-sm);
  border-radius: var(--radius-pill);
  background: var(--color-field);
  color: var(--color-text-secondary);
  font-size: 0.875rem;
}

.online {
  color: var(--color-accent);
}

.details summary {
  color: var(--color-text-secondary);
  cursor: pointer;
  font-size: 0.875rem;
}

.details[open] > summary {
  margin-block-end: var(--space-sm);
}

.details code, .confirmation code {
  display: block;
  overflow-wrap: anywhere;
  user-select: all;
}

.confirmation {
  padding: var(--space-md);
  border: var(--border-width) solid var(--color-error);
  border-radius: var(--radius-control);
}

.progress {
  inline-size: 100%;
  block-size: 0.5rem;
  accent-color: var(--color-accent);
}

.error {
  color: var(--color-error);
}
</style>
