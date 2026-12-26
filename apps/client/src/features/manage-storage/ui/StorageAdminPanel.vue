<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { StorageNode, StorageOverview, StoragePairing } from '../../../shared/platform'
import { computed, nextTick, onMounted, onUnmounted, ref, shallowRef } from 'vue'
import { useI18n } from 'vue-i18n'
import {
  cancelStorageJob, clearStorageHistory, createStoragePairing, forgetStorageNode, readStorageOverview,
  requiresProfileRefresh, retryStorageJob, revokeStorageNode, updateStorageNode, updateStoragePolicy,
} from '../../../shared/platform'
import { notify, UiButton, UiDisclosure, UiField, UiPanel, UiSelect, UiSwitch } from '../../../shared/ui'
import { useStoragePolicyForm } from '../model/useStoragePolicyForm'
import StorageJobList from './StorageJobList.vue'
import StorageNodeDiagnostics from './StorageNodeDiagnostics.vue'

const emit = defineEmits<{ expired: [] }>()
const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const overview = ref<StorageOverview>()
const denied = ref(false)
const busy = ref(false)
const error = ref<keyof Messages>()
const { budget, concurrency, enabled, cacheBudget, cacheTtl, canSave, dirty, applyPolicy, updatedPolicy } = useStoragePolicyForm(overview)
const revokeId = ref('')
const forgetId = ref('')
const showHistory = ref(false)
const selectedNode = ref('')
const fullQueue = ref(false)
const headerAction = shallowRef<HTMLElement>()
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
    { label: 'storageWaitingJobs', count: queue.retry },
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
const inventory = computed(() => overview.value?.queue.inventory ?? [])
const stored = computed(() => inventory.value.reduce((sum, item) => sum + item.ready_bytes, 0))
const cached = computed(() => inventory.value.reduce((sum, item) => sum + (item.cache_bytes ?? 0), 0))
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
  const policy = updatedPolicy(overview.value.policy)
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

onMounted(async () => { await nextTick(); headerAction.value = document.getElementById('storage-header-action') ?? undefined; void refresh() })
onUnmounted(() => {
  disposed = true
  clearPairing()
})
</script>

<template>
  <p v-if="denied" role="alert" :class="$style.error">
    {{ t('storageAccessDenied') }}
  </p>
  <section v-else :class="[$style.storage, fullQueue && $style['full-queue']]" :aria-label="t('storageHeading')" :aria-busy="busy">
    <div :class="[$style.row, $style.intro]">
      <div :class="$style.copy">
        <p :class="$style.muted">
          {{ t('storageDescription') }}
        </p>
      </div>
      <Teleport v-if="headerAction" :to="headerAction">
        <UiButton :disabled="busy || dirty" @click="refresh">
          {{ t('storageRefresh') }}
        </UiButton>
      </Teleport>
      <UiButton v-else :disabled="busy || dirty" @click="refresh">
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
      <UiPanel v-show="!fullQueue" :class="[$style.group, $style.overview]">
        <h3>{{ t('storageOverview') }}</h3>
        <div :class="$style['usage-total']">
          <strong>{{ size(stored) }}</strong><span> / {{ size(overview.policy.disk_budget_bytes) }}</span><span :class="$style.muted">{{ t('storageReadyFiles', { count: verified }) }}</span>
        </div>
        <progress v-if="overview.policy.disk_budget_bytes > 0" :class="$style.progress" :value="stored" :max="overview.policy.disk_budget_bytes" :aria-label="t('storageRegisteredUsage')" />
        <div :class="$style.stats">
          <div :class="$style.stat">
            <strong>{{ size(cached) }}</strong>
            <span>{{ t('storageCacheSize') }}</span>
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
        <p :class="$style.muted">
          {{ t('storageRegisteredUsage') }}
        </p>
        <div :class="$style.row">
          <div :class="$style.copy">
            <strong>{{ t('storageAutoFill') }}</strong>
            <p :class="$style.muted">
              {{ t('storageAutoFillHint') }}
            </p>
          </div>
          <UiSwitch id="storage-auto-fill" v-model="enabled" :label="t('storageAutoFill')" :disabled="busy" />
        </div>
        <p v-if="!online" :class="$style.muted">
          {{ t('storageNoConnected') }}
        </p>
        <p v-if="overview.queue.counts.failed" :class="$style.error">
          {{ t('storageFailedHint') }}
        </p>
      </UiPanel>

      <UiPanel v-show="!fullQueue" :class="[$style.group, $style.policy]">
        <h3>{{ t('storagePolicyHeading') }}</h3>
        <form :class="$style.group" @submit.prevent="saveLimits">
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
            <div :class="$style.copy">
              <UiField id="storage-cache-budget" v-model="cacheBudget" :label="t('storageCacheBudget')" :disabled="busy" />
              <p :class="$style.muted">
                {{ t('storageCacheBudgetHint') }}
              </p>
            </div>
            <div :class="$style.copy">
              <UiField id="storage-cache-ttl" v-model="cacheTtl" :label="t('storageCacheTtl')" :disabled="busy" />
              <p :class="$style.muted">
                {{ t('storageCacheTtlHint') }}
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

      <UiPanel v-show="!fullQueue" :class="[$style.group, $style.nodes]">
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
              <button type="button" :class="$style['node-button']" :aria-expanded="selectedNode === node.id" @click="selectedNode = selectedNode === node.id ? '' : node.id">
                {{ node.display_name || node.endpoint }}
              </button>
              <span :class="[$style.status, node.enabled && node.online && $style.online]">
                {{ t(node.enabled ? (node.online ? 'storageOnline' : 'storageOffline') : 'storageRevoked') }}
              </span>
            </div>
            <div v-show="selectedNode === node.id" :class="$style.group">
              <StorageNodeDiagnostics :node="node" :muted-class="$style.muted" :error-class="$style.error" />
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
            </div>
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

      <UiPanel :class="[$style.group, $style.queue]">
        <div :class="$style.row">
          <h3>{{ t('storageActivity') }}</h3><UiButton variant="ghost" :aria-expanded="fullQueue" @click="fullQueue = !fullQueue">
            {{ t(fullQueue ? 'storageOverview' : 'storageHistory') }}
          </UiButton>
        </div>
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
        <UiDisclosure :label="t('storageHistory')" :open="fullQueue" :class="$style.details">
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
          <StorageJobList
            v-else :jobs="visibleJobs" :disabled="busy || dirty" :classes="$style" :compact="fullQueue"
            @retry="id => action(() => retryStorageJob(id))" @remove="removeJob"
          />
        </UiDisclosure>
      </UiPanel>
    </template>
  </section>
</template>

<style module lang="scss" src="./StorageAdminPanel.module.scss"></style>
