<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { StorageNode, StorageOverview, StoragePairing, StoragePolicy } from '../../../shared/platform'
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import {
  cancelStorageJob, clearStorageHistory, createStoragePairing, forgetStorageNode, readStorageOverview,
  requiresProfileRefresh, retryStorageJob, revokeStorageNode, updateStorageNode, updateStoragePolicy,
} from '../../../shared/platform'
import { notify, UiButton, UiDisclosure, UiField, UiPanel, UiSelect, UiSwitch } from '../../../shared/ui'
import StorageJobDetails from './StorageJobDetails.vue'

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
const forgetId = ref('')
const showHistory = ref(false)
const nodeId = ref('')
const endpoint = ref('')
const role = ref<'builtin' | 'external'>('builtin')
const pairName = ref('')
const pairing = ref<StoragePairing>()
const nodeSettings = ref<Record<string, { name: string; preferred: boolean; maxJobs: string }>>({})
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
  const bytes = Math.round(Number(budget.value) * 1e9)
  const jobs = Number(concurrency.value)
  return Number.isSafeInteger(bytes) && bytes > 0 && Number.isInteger(jobs) && jobs >= 1 && jobs <= 16
})
const dirty = computed(() => {
  const policy = overview.value?.policy
  return !!policy && (enabled.value !== policy.auto_fill_enabled
    || Math.round(Number(budget.value) * 1e9) !== policy.disk_budget_bytes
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
const roleOptions = computed(() => [
  { value: 'builtin' as const, label: t('storageRoleBuiltin') },
  { value: 'external' as const, label: t('storageRoleExternal') },
])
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
  revokeId.value = ''
  forgetId.value = ''
  applyPolicy(next.policy)
  const settings: Record<string, { name: string; preferred: boolean; maxJobs: string }> = {}
  for (const node of next.nodes.items) {
    settings[node.id] = {
      name: node.display_name ?? '',
      preferred: node.preferred,
      maxJobs: node.max_concurrent_jobs === null ? '' : String(node.max_concurrent_jobs),
    }
  }
  nodeSettings.value = settings
}

function nodeCanSave(node: StorageNode) {
  const settings = nodeSettings.value[node.id]
  if (!settings) return false
  if (settings.maxJobs === '') return true
  const jobs = Number(settings.maxJobs)
  return Number.isInteger(jobs) && jobs >= 1 && jobs <= 16
}

function saveNode(node: StorageNode) {
  const settings = nodeSettings.value[node.id]
  if (!settings || !nodeCanSave(node)) return
  return action(async () => {
    await updateStorageNode(node.id, {
      display_name: settings.name.trim() || null,
      preferred: settings.preferred,
      max_concurrent_jobs: settings.maxJobs === '' ? null : Number(settings.maxJobs),
    })
    if (!disposed) notify.success(t('storageNodeSaved'))
  })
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

function forgetNode(id: string) {
  return action(async () => {
    await forgetStorageNode(id)
    forgetId.value = ''
    if (!disposed) notify.success(t('storageNodeForgotten'))
  })
}

function removeJob(id: string) {
  return action(async () => {
    await cancelStorageJob(id)
    if (!disposed) notify.success(t('storageJobRemoved'))
  })
}

function refresh() {
  return action(load, false)
}

function saveLimits() {
  if (!overview.value || !canSave.value || !dirty.value) return
  const policy = {
    ...overview.value.policy,
    auto_fill_enabled: enabled.value,
    disk_budget_bytes: Math.round(Number(budget.value) * 1e9),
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
    const result = await createStoragePairing(
      nodeId.value.trim(),
      endpoint.value.trim(),
      role.value,
      pairName.value.trim() || null,
    )
    if (disposed) return
    pairing.value = result
    pairingTimer = setTimeout(clearPairing, Math.max(0, result.expires_at_ms - Date.now()))
  }, false)
}

function size(bytes: number | null) {
  if (bytes === null) return t('storageUnknownSize')
  if (bytes >= 1e9) return t('storageGb', { size: numberFormat.value.format(bytes / 1e9) })
  if (bytes >= 1e6) return t('storageMb', { size: numberFormat.value.format(bytes / 1e6) })
  if (bytes >= 1e3) return t('storageKb', { size: numberFormat.value.format(bytes / 1e3) })
  return t('storageBytes', { size: numberFormat.value.format(bytes) })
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
    case 'resolve': return t('storageAudio')
    case 'audio': return t('storageAudio')
    case 'artwork': return t('storageArtwork')
    case 'lyrics': return t('storageLyrics')
    default: return kind
  }
}

onMounted(refresh)
onUnmounted(() => {
  disposed = true
  clearPairing()
})
function failureLabel(code: string): string {
  switch (code) {
    case 'PERMISSION_DENIED': return t('storagePermissionDenied')
    case 'IO_ERROR': return t('storageIoError')
    case 'DATABASE_ERROR': return t('storageDatabaseError')
    case 'SOURCE_UNAVAILABLE': return t('storageDiagnostics.sourceUnavailable')
    case 'INVALID_MEDIA': return t('storageDiagnostics.invalidMedia')
    case 'NETWORK': return t('storageDiagnostics.network')
    case 'DISK_FULL': return t('storageDiagnostics.diskFull')
    case 'LEASE_EXPIRED': return t('storageDiagnostics.leaseExpired')
    case 'RIGHTS_UNVERIFIED': return t('storageDiagnostics.rights')
    case 'INTERNAL': return t('storageDiagnostics.internal')
    case 'OWNER_CANCELLED': return t('storageCancelled')
    default: return code
  }
}

</script>

<template>
  <p v-if="denied" role="alert" :class="$style.error">
    {{ t('storageAccessDenied') }}
  </p>
  <section v-else :class="$style.storage" :aria-label="t('storageHeading')" :aria-busy="busy">
    <div :class="$style.row">
      <div :class="$style.copy">
        <h2>{{ t('storageHeading') }}</h2>
        <p :class="$style.muted">
          {{ t('storageDescription') }}
        </p>
      </div>
      <UiButton :disabled="busy || dirty" @click="refresh">
        {{ t('storageRefresh') }}
      </UiButton>
    </div>
    <p v-if="error" role="alert" :class="$style.error">
      {{ t(error) }}
    </p>
    <p v-if="busy && !overview" role="status" :class="$style.muted">
      {{ t('storageLoading') }}
    </p>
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
        <p v-if="!online" :class="$style.muted">
          {{ t('storageNoConnected') }}
        </p>
        <p v-if="overview.queue.counts.failed" :class="$style.error">
          {{ t('storageFailedHint') }}
        </p>
      </UiPanel>

      <UiPanel :class="$style.group">
        <h3>{{ t('storagePolicyHeading') }}</h3>
        <form :class="$style.group" @submit.prevent="saveLimits">
          <div :class="$style.row">
            <div :class="$style.copy">
              <strong>{{ t('storageAutoFill') }}</strong>
              <p :class="$style.muted">
                {{ t('storageAutoFillHint') }}
              </p>
            </div>
            <UiSwitch id="storage-auto-fill" v-model="enabled" :label="t('storageAutoFill')" :disabled="busy" />
          </div>
          <div :class="$style.fields">
            <div :class="$style.copy">
              <UiField id="storage-budget" v-model="budget" :label="t('storageBudget')" :disabled="busy" />
              <p :class="$style.muted">
                {{ t('storageBudgetHint') }}
              </p>
            </div>
            <div :class="$style.copy">
              <UiField id="storage-concurrency" v-model="concurrency" :label="t('storageConcurrency')" :disabled="busy" />
              <p :class="$style.muted">
                {{ t('storageConcurrencyHint') }}
              </p>
            </div>
          </div>
          <div v-if="dirty" :class="$style.actions">
            <UiButton variant="ghost" :disabled="busy" @click="applyPolicy(overview.policy)">
              {{ t('storageCancelChanges') }}
            </UiButton>
            <UiButton id="storage-save-policy" variant="primary" type="submit" :disabled="busy || !canSave">
              {{ t('storageSave') }}
            </UiButton>
          </div>
        </form>
      </UiPanel>

      <UiPanel :class="$style.group">
        <h3>{{ t('storageNodes') }}</h3>
        <p :class="$style.muted">
          {{ t('storageNodesHint') }}
        </p>
        <p v-if="!overview.nodes.items.length" :class="$style.muted">
          {{ t('storageNoNodes') }}
        </p>
        <ul v-else :class="$style.items">
          <li v-for="node in overview.nodes.items" :key="node.id">
            <div :class="$style.row">
              <strong :class="$style.copy">{{ node.display_name || node.endpoint }}</strong>
              <span :class="[$style.status, node.enabled && node.online && $style.online]">
                {{ t(node.enabled ? (node.online ? 'storageOnline' : 'storageOffline') : 'storageRevoked') }}
              </span>
            </div>
            <p v-if="node.capabilities?.sources?.length" :class="$style.muted">
              {{ t('storageNodeSources', { sources: node.capabilities?.sources.join(', ') }) }}
            </p>
            <template v-if="node.disk_free_bytes !== null && node.disk_total_bytes !== null">
              <p :class="$style.muted">
                {{ t('storageDisk', { free: numberFormat.format(node.disk_free_bytes / 1e9), total: numberFormat.format(node.disk_total_bytes / 1e9) }) }}
              </p>
              <progress v-if="node.disk_total_bytes > 0" :class="$style.progress" :value="node.disk_total_bytes - node.disk_free_bytes" :max="node.disk_total_bytes" :aria-label="t('storageDisk', { free: numberFormat.format(node.disk_free_bytes / 1e9), total: numberFormat.format(node.disk_total_bytes / 1e9) })" />
            </template>
            <div v-for="item in inventory.filter(item => item.node_id === node.id)" :key="item.node_id" :class="$style.copy">
              <p>{{ t('storageReadyFiles', { count: item.ready }) }} · {{ size(item.ready_bytes) }}</p>
              <p v-if="item.pending || item.missing || item.corrupt" :class="$style.muted">
                {{ t('storageInventoryProblems', { pending: item.pending, missing: item.missing, corrupt: item.corrupt }) }}
              </p>
              <p v-else :class="$style.muted">
                {{ t('storageHealthy') }}
              </p>
            </div>
            <UiDisclosure :label="t('storageNodeSettings')" :class="$style.details" compact>
              <form v-if="nodeSettings[node.id]" :class="$style.group" @submit.prevent="saveNode(node)">
                <UiField
                  :id="`storage-node-name-${node.id}`" v-model="nodeSettings[node.id].name"
                  :label="t('storageNodeName')" :disabled="busy" :max-length="64"
                />
                <p :class="$style.muted">
                  {{ t('storageNodeNameHint') }}
                </p>
                <UiSwitch
                  :id="`storage-node-preferred-${node.id}`" v-model="nodeSettings[node.id].preferred"
                  :label="t('storageNodePreferred')" :disabled="busy"
                />
                <p :class="$style.muted">
                  {{ t('storageNodePreferredHint') }}
                </p>
                <UiField
                  :id="`storage-node-max-jobs-${node.id}`" v-model="nodeSettings[node.id].maxJobs"
                  :label="t('storageNodeMaxJobs')" :disabled="busy" :max-length="2"
                />
                <p :class="$style.muted">
                  {{ t('storageNodeMaxJobsHint') }}
                </p>
                <div :class="$style.actions">
                  <UiButton variant="primary" type="submit" :disabled="busy || !nodeCanSave(node)">
                    {{ t('storageSave') }}
                  </UiButton>
                </div>
              </form>
            </UiDisclosure>
            <div v-if="!node.enabled" :class="$style.actions">
              <UiButton v-if="forgetId !== node.id" variant="ghost" :disabled="busy || dirty" @click="forgetId = node.id">
                {{ t('storageForgetNode') }}
              </UiButton>
              <template v-else>
                <p :class="$style.muted">
                  {{ t('storageForgetConfirm') }}
                </p>
                <UiButton variant="ghost" :disabled="busy" @click="forgetId = ''">
                  {{ t('storageCancelChanges') }}
                </UiButton>
                <UiButton :disabled="busy || dirty" @click="forgetNode(node.id)">
                  {{ t('storageForgetNode') }}
                </UiButton>
              </template>
            </div>
            <UiDisclosure :label="t('storageTechnical')" :class="$style.details" compact>
              <code>{{ node.id }}</code>
              <div v-if="node.enabled" :class="$style.actions">
                <UiButton v-if="revokeId !== node.id" variant="ghost" :disabled="busy || dirty" @click="revokeId = node.id">
                  {{ t('storageRevoke') }}
                </UiButton>
                <template v-else>
                  <p :class="$style.error">
                    {{ t('storageRevokeConfirm') }}
                  </p>
                  <UiButton variant="ghost" :disabled="busy" @click="revokeId = ''">
                    {{ t('storageRevokeCancel') }}
                  </UiButton>
                  <UiButton :disabled="busy || dirty" @click="action(() => revokeStorageNode(node.id))">
                    {{ t('storageRevoke') }}
                  </UiButton>
                </template>
              </div>
            </UiDisclosure>
          </li>
        </ul>
        <UiDisclosure :label="t('storagePairHeading')" :class="$style.details">
          <p :class="$style.muted">
            {{ t('storagePairHelp') }}
          </p>
          <form :class="$style.group" @submit.prevent="pair">
            <UiField id="storage-node-id" v-model="nodeId" :label="t('storageNodeId')" :disabled="busy" :max-length="36" />
            <UiField id="storage-endpoint" v-model="endpoint" :label="t('storageEndpoint')" type="url" :disabled="busy" :max-length="2048" />
            <UiSelect id="storage-node-role" v-model="role" :label="t('storageNodeRole')" :options="roleOptions" :disabled="busy" />
            <p :class="$style.muted">
              {{ t('storageNodeRoleHint') }}
            </p>
            <UiField id="storage-node-pair-name" v-model="pairName" :label="t('storageNodeName')" :disabled="busy" :max-length="64" />
            <p :class="$style.muted">
              {{ t('storageNodePairNameHint') }}
            </p>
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
        </UiDisclosure>
      </UiPanel>

      <UiPanel :class="$style.group">
        <h3>{{ t('storageActivity') }}</h3>
        <p :class="$style.muted">
          {{ t('storageQueueHelp') }}
        </p>
        <p :class="$style.muted">
          {{ t('storageRemoveJobHint') }}
        </p>
        <div :class="$style.stats">
          <div v-for="item in counts" :key="item.label" :class="$style.stat">
            <strong>{{ item.count }}</strong>
            <span>{{ t(item.label) }}</span>
          </div>
        </div>
        <UiDisclosure :label="t('storageHistory')" open :class="$style.details">
          <p :class="$style.muted">
            {{ t('storageRecentJobs') }}
          </p>
          <div :class="$style.row">
            <UiButton variant="ghost" @click="showHistory = !showHistory">
              {{ t(showHistory ? 'storageFilterActive' : 'storageFilterAll') }}
            </UiButton>
            <UiButton variant="ghost" :disabled="busy || dirty || !canClearHistory" @click="action(clearStorageHistory)">
              {{ t('storageClearHistory') }}
            </UiButton>
          </div>
          <p :class="$style.muted">
            {{ t('storageClearHistoryHint') }}
          </p>
          <p v-if="!visibleJobs.length" :class="$style.muted">
            {{ t('storageNoJobs') }}
          </p>
          <ul v-else :class="$style.items">
            <li v-for="job in visibleJobs" :key="job.id">
              <div :class="$style.row">
                <strong :class="$style.copy">{{ job.title || t('storageUnknownTarget') }}</strong>
                <span :class="$style.status">{{ jobStatus(job.status) }}</span>
              </div>
              <p :class="$style.muted">
                {{ jobKind(job.kind) }}
                <template v-if="job.local_import || ['transferring', 'transferred', 'transfer_failed'].includes(job.diagnostics?.local_state ?? '')">
                  · {{ t('storageLocalImport') }}
                </template>
                <template v-else-if="job.kind === 'resolve'">
                  · {{ t('storageResolve') }}
                </template>
                · {{ t('storageAttempts', { count: job.attempt }) }}
              </p>
              <p v-if="job.diagnostics && ['queued', 'running', 'retry', 'failed'].includes(job.status)" :class="$style.muted">
                {{ job.kind === 'artwork' && ['client_online', 'client_offline', 'no_reported_copy'].includes(job.diagnostics.local_state) ? t(`storageDiagnostics.artwork.${job.diagnostics.local_state}`) : t(`storageDiagnostics.local.${job.diagnostics.local_state}`) }}
                <template v-if="job.diagnostics.local_reason">
                  · {{ t(`storageDiagnostics.reason.${job.diagnostics.local_reason}`) }}
                </template>
              </p>
              <p v-if="job.error_code && !(job.status === 'running' && job.diagnostics?.local_state === 'transferring' && job.error_code === 'SOURCE_UNAVAILABLE')" :class="$style.error">
                {{ job.diagnostics?.local_state === 'transfer_failed' && job.error_code === 'SOURCE_UNAVAILABLE' ? t('storageDiagnostics.local.transfer_failed') : failureLabel(job.error_code) }}
              </p>
              <p v-if="job.error_code === 'SOURCE_UNAVAILABLE' && job.diagnostics?.known_sources.length === 1 && job.diagnostics.known_sources[0] === 'flacora' && job.diagnostics.local_state !== 'transferring'" :class="$style.muted">
                {{ t('storageDiagnostics.flacoraLocal') }}
              </p>
              <div :class="$style.actions">
                <UiButton v-if="job.status === 'failed' || (job.status === 'cancelled' && job.error_code === 'OWNER_CANCELLED')" variant="ghost" :disabled="busy || dirty" @click="action(() => retryStorageJob(job.id))">
                  {{ t('storageRetryJob') }}
                </UiButton>
                <UiButton v-if="['queued', 'running', 'retry', 'failed'].includes(job.status)" variant="ghost" :disabled="busy || dirty" @click="removeJob(job.id)">
                  {{ t('storageRemoveJob') }}
                </UiButton>
              </div>
              <UiDisclosure :label="t('storageTechnical')" :class="$style.details" compact>
                <StorageJobDetails :job="job" :muted-class="$style.muted" />
              </UiDisclosure>
            </li>
          </ul>
        </UiDisclosure>
      </UiPanel>
    </template>
  </section>
</template>

<style module lang="scss" src="./StorageAdminPanel.module.scss"></style>
