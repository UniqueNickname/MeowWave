<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { StorageDeleteCandidate, StorageOverview, StoragePairing, StoragePolicy } from '../../../shared/platform'
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import {
  cancelStorageBatch, clearStorageHistory, createStorageBatch, createStoragePairing, deleteStorageObject, readStorageOverview,
  requiresProfileRefresh, retryStorageJob, revokeStorageNode, updateStoragePolicy,
} from '../../../shared/platform'
import { UiButton, UiField } from '../../../shared/ui'

const emit = defineEmits<{ expired: [] }>()
const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const overview = ref<StorageOverview>()
const denied = ref(false)
const busy = ref(false)
const error = ref<keyof Messages>()
const budget = ref('')
const concurrency = ref('')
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
const nodeIdPattern = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i
const canPair = computed(() => nodeIdPattern.test(nodeId.value.trim()) && !!endpoint.value.trim())
const numberFormat = computed(() => new Intl.NumberFormat(locale.value, { maximumFractionDigits: 1 }))
const dateFormat = computed(() => new Intl.DateTimeFormat(locale.value, { dateStyle: 'short', timeStyle: 'short' }))

function applyPolicy(policy: StoragePolicy) {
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
    error.value = reason === 'SYNC_CONFLICT' ? 'storageConflict' : 'storageActionFailed'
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

function setPolicy(enabled: boolean) {
  if (!overview.value) return
  const policy = { ...overview.value.policy, auto_fill_enabled: enabled }
  return action(() => updateStoragePolicy(policy))
}

function saveLimits() {
  if (!overview.value || !canSave.value) return
  const policy = {
    ...overview.value.policy,
    disk_budget_bytes: Number(budget.value) * 1e9,
    max_concurrent_jobs: Number(concurrency.value),
  }
  return action(() => updateStoragePolicy(policy))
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
  })
}

function size(bytes: number | null) {
  return bytes === null ? '—' : numberFormat.value.format(bytes / 1e9)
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
    <UiButton :disabled="busy" @click="refresh">
      {{ t('storageRefresh') }}
    </UiButton>
    <p v-if="error" role="alert" :class="$style.error">
      {{ t(error) }}
    </p>
    <p v-if="busy" role="status" :class="$style.muted">
      {{ t('storageLoading') }}
    </p>
    <template v-if="overview">
      <section :class="$style.group">
        <strong>{{ t('storageAutoFill') }}: {{ t(overview.policy.auto_fill_enabled ? 'storageEnabled' : 'storageDisabled') }}</strong>
        <UiButton :disabled="busy" @click="setPolicy(!overview.policy.auto_fill_enabled)">
          {{ t(overview.policy.auto_fill_enabled ? 'storageDisable' : 'storageEnable') }}
        </UiButton>
        <form :class="$style.group" @submit.prevent="saveLimits">
          <UiField id="storage-budget" v-model="budget" :label="t('storageBudget')" :disabled="busy" />
          <UiField id="storage-concurrency" v-model="concurrency" :label="t('storageConcurrency')" :disabled="busy" />
          <UiButton type="submit" :disabled="busy || !canSave">
            {{ t('storageSave') }}
          </UiButton>
        </form>
      </section>
      <section :class="$style.group">
        <h4>{{ t('storageNodes') }}</h4>
        <p v-if="!overview.nodes.items.length" :class="$style.muted">
          {{ t('storageNoNodes') }}
        </p>
        <ul :class="$style.items">
          <li v-for="node in overview.nodes.items" :key="node.id">
            <strong>{{ node.endpoint }}</strong>
            <span>{{ node.id }}</span>
            <span>{{ t(node.enabled ? (node.online ? 'storageOnline' : 'storageOffline') : 'storageRevoked') }}</span>
            <span>{{ t('storageDisk', { free: size(node.disk_free_bytes), total: size(node.disk_total_bytes) }) }}</span>
            <UiButton v-if="node.enabled" variant="ghost" :disabled="busy" @click="action(() => revokeStorageNode(node.id))">
              {{ t('storageRevoke') }}
            </UiButton>
          </li>
        </ul>
        <form :class="$style.group" @submit.prevent="pair">
          <UiField id="storage-node-id" v-model="nodeId" :label="t('storageNodeId')" :disabled="busy" :max-length="36" />
          <UiField id="storage-endpoint" v-model="endpoint" :label="t('storageEndpoint')" type="url" :disabled="busy" :max-length="2048" />
          <UiButton type="submit" :disabled="busy || !canPair">
            {{ t('storageCreatePairing') }}
          </UiButton>
        </form>
        <div v-if="pairing" :class="$style.group" role="status">
          <span>{{ t('storagePairingExpires', { time: dateFormat.format(pairing.expires_at_ms) }) }}</span>
          <code>{{ pairing.token }}</code>
          <UiButton variant="ghost" @click="clearPairing">
            {{ t('storageHideToken') }}
          </UiButton>
        </div>
      </section>
      <section :class="$style.group">
        <h4>{{ t('storageInventory') }}</h4>
        <p v-if="!overview.queue.inventory?.length" :class="$style.muted">
          {{ t('storageNoNodes') }}
        </p>
        <ul :class="$style.items">
          <li v-for="item in overview.queue.inventory" :key="item.node_id">
            <strong>{{ item.node_id }}</strong>
            <span>{{ t('storageInventoryReady', { count: item.ready, size: size(item.ready_bytes) }) }}</span>
            <span>{{ t('storageInventoryProblems', { pending: item.pending, missing: item.missing, corrupt: item.corrupt }) }}</span>
          </li>
        </ul>
      </section>
      <section v-if="overview.queue.deletion_candidates?.length" :class="$style.group">
        <h4>{{ t('storageDeleteHeading') }}</h4>
        <p :class="$style.muted">{{ t('storageDeleteHelp') }}</p>
        <ul :class="$style.items">
          <li v-for="item in overview.queue.deletion_candidates" :key="item.node_id + item.object_key">
            <code>{{ item.object_key }}</code>
            <span>{{ item.node_id }}</span>
            <span>{{ t('storageDeleteDetails', { count: item.references, size: numberFormat.format(item.size_bytes / 1e6) }) }}</span>
            <UiButton variant="ghost" :disabled="busy" @click="chooseRemoval(item)">
              {{ t('storageDeleteChoose') }}
            </UiButton>
          </li>
        </ul>
        <form v-if="selectedRemoval" :class="$style.group" @submit.prevent="confirmRemoval">
          <code>{{ selectedRemoval.object_key }}</code>
          <p>{{ t('storageDeleteWarning', { count: selectedRemoval.references }) }}</p>
          <UiField id="storage-delete-confirm" v-model="removalConfirmation" :label="t('storageDeleteConfirm')" :max-length="64" :disabled="busy" />
          <UiButton type="submit" :disabled="busy || removalConfirmation !== selectedRemoval.object_key">
            {{ t('storageDeleteSubmit') }}
          </UiButton>
          <UiButton variant="ghost" :disabled="busy" @click="clearRemoval">
            {{ t('storageDeleteCancel') }}
          </UiButton>
        </form>
      </section>
      <section :class="$style.group">
        <h4>{{ t('storageQueue') }}</h4>
        <div :class="$style.counts">
          <span v-for="item in counts" :key="item.label">{{ t(item.label) }}: {{ item.count }}</span>
        </div>
        <UiButton :disabled="busy" @click="action(createStorageBatch)">
          {{ t('storageScheduleMissing') }}
        </UiButton>
        <p :class="$style.muted">
          {{ t('storageQueueHelp') }}
        </p>
        <ul :class="$style.items">
          <li v-for="batch in overview.queue.batches" :key="batch.id">
            <strong>{{ t('storageBatch') }} · {{ dateFormat.format(batch.created_at) }}</strong>
            <span>{{ t('storageBatchJobs', { count: batch.active_jobs }) }}</span>
            <span v-if="batch.cancelled_at">{{ t('storageCancelled') }}</span>
            <UiButton v-else-if="batch.active_jobs > 0" variant="ghost" :disabled="busy" @click="action(() => cancelStorageBatch(batch.id))">
              {{ t('storageCancelBatch') }}
            </UiButton>
          </li>
        </ul>
        <div :class="$style['history-header']">
          <p :class="$style.muted">
            {{ t('storageRecentJobs') }}
          </p>
          <UiButton variant="ghost" :disabled="busy || !canClearHistory" @click="action(clearStorageHistory)">
            {{ t('storageClearHistory') }}
          </UiButton>
        </div>
        <ul :class="$style.items">
          <li v-for="job in overview.queue.items" :key="job.id">
            <strong>{{ jobKind(job.kind) }} · {{ jobStatus(job.status) }}</strong>
            <span>{{ job.recording_id || job.release_id }}</span>
            <span>{{ t('storageAttempts', { count: job.attempt }) }}</span>
            <code v-if="job.error_code">{{ job.error_code }}</code>
            <UiButton v-if="job.status === 'failed'" variant="ghost" :disabled="busy" @click="action(() => retryStorageJob(job.id))">
              {{ t('storageRetryJob') }}
            </UiButton>
          </li>
        </ul>
      </section>
    </template>
  </section>
</template>

<style module lang="scss">
.storage,
.group {
  display: grid;
  gap: var(--space-sm);
  min-inline-size: 0;
}

.storage h3,
.storage h4,
.storage p {
  margin: 0;
}

.group {
  padding-block: var(--space-sm);
}

.items {
  display: grid;
  gap: var(--space-xs);
  padding: 0;
  margin: 0;
  list-style: none;
}

.items li {
  display: grid;
  gap: var(--space-xs);
  padding: var(--space-sm);
  border-radius: var(--radius-control);
  overflow-wrap: anywhere;
  background: var(--color-elevated);
}

.history-header {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-xs);
}

.counts {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-sm);
}

.muted {
  color: var(--color-text-secondary);
}

.error {
  color: var(--color-error);
}
</style>
