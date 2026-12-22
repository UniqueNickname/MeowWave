<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AudioImportAction, AudioImportJob } from '../../../shared/platform'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { localAudioScan } from '../../../shared/platform'
import { UiButton } from '../../../shared/ui'

const props = defineProps<{ start?: { id: string; revision: number; offer_to_storage: boolean }; scanId?: string; scanTotal?: number }>()
const emit = defineEmits<{ busy: [boolean]; status: [AudioImportJob | undefined]; ready: [boolean]; started: [boolean] }>()
const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const job = ref<AudioImportJob>()
const busy = ref(false)
const error = ref(false)
const ready = ref(false)
const hasScanTotal = computed(() => job.value?.scan_total != null || Boolean(job.value?.scan_id && job.value.scan_id === props.scanId && props.scanTotal))
const selectedTotal = computed(() => Math.max(job.value?.total ?? 0, job.value?.scan_total
  ?? (job.value?.scan_id && job.value.scan_id === props.scanId ? props.scanTotal ?? 0 : 0)))
const unselected = computed(() => Math.max(0, selectedTotal.value - (job.value?.total ?? 0)))
const terminal = computed(() => job.value?.state === 'finished' || job.value?.state === 'canceled')
const partial = computed(() => job.value?.state === 'finished' && !!(unselected.value || job.value.failed || job.value.canceled))
const previousJob = computed(() => !!props.scanId && !!job.value?.scan_id && props.scanId !== job.value.scan_id && terminal.value)
const running = computed(() => job.value?.state === 'queued' || job.value?.state === 'active' || !!job.value?.stage)
const inFlight = computed(() => busy.value || running.value || job.value?.state === 'paused')
const displayBytes = computed(() => {
  const total = job.value?.total_bytes ?? 0
  const [unit, scale] = total >= 1e6 ? ['megabyte', 1e6] : total >= 1e3 ? ['kilobyte', 1e3] : ['byte', 1]
  const formatter = new Intl.NumberFormat(locale.value, { maximumFractionDigits: 1, style: 'unit', unit })
  return (bytes: number) => formatter.format(bytes / scale)
})
let next: number | undefined
let disposed = false
let statusToken = 0
function stopPolling() { window.clearTimeout(next) }
function schedule() {
  stopPolling()
  if (running.value && !disposed)
    next = window.setTimeout(() => { void refresh() }, 1200)
}
async function refresh() {
  const token = ++statusToken
  try {
    const result = await localAudioScan({ operation: 'import_status', id: job.value?.id })
    if (!disposed && token === statusToken && result.kind === 'import_status') {
      job.value = result.job ?? undefined
      error.value = false
    }
  } catch {
    if (!disposed) error.value = true
  } finally {
    if (token === statusToken) { ready.value = true; schedule() }
  }
}
async function act(change: AudioImportAction | { id: string; revision: number; offer_to_storage: boolean }) {
  if (busy.value) return
  statusToken++
  busy.value = true
  error.value = false
  stopPolling()
  try {
    const saved = job.value
    const result = typeof change !== 'string'
      ? await localAudioScan({ operation: 'start_import', ...change })
      : saved && await localAudioScan({ operation: 'control_import', id: saved.id, revision: saved.revision, action: change })
    if (!result || result.kind !== 'import_status' || !result.job)
      throw new Error('Import acknowledgement missing')
    if (!disposed) {
      job.value = result.job
      if (typeof change !== 'string') emit('started', true)
    }
  } catch {
    if (!disposed) {
      await refresh()
      error.value = true
      if (typeof change !== 'string') emit('started', false)
    }
  } finally {
    busy.value = false
    schedule()
  }
}
watch(() => props.start, (request) => { if (request) void act(request) })
watch(inFlight, value => emit('busy', value), { immediate: true })
watch(job, value => emit('status', value), { immediate: true })
watch(ready, value => emit('ready', value), { immediate: true })
onScopeDispose(() => { disposed = true; stopPolling() })
void refresh()
</script>

<template>
  <section v-if="job && !previousJob || error" :class="$style.job" :aria-label="t('localAudioImport.heading')">
    <strong>{{ t('localAudioImport.heading') }}</strong>
    <p v-if="error" role="alert">
      {{ t('localAudioImport.error') }}
    </p>
    <UiButton v-if="error" variant="soft" :disabled="busy" @click="refresh">
      {{ t('localAudioFlow.queueRetry') }}
    </UiButton>
    <template v-if="job">
      <div :class="$style.summary" role="status" aria-live="polite">
        <h3>{{ t(partial ? 'localAudioFlow.partial' : `localAudioImport.state.${job.stage ?? job.state}`) }}</h3>
        <strong>{{ t(hasScanTotal ? 'localAudioImport.progress' : 'localAudioFlow.progressSelected', { count: job.imported, total: selectedTotal }) }}</strong>
        <p v-if="job.imported">
          {{ t(terminal ? 'localAudioFlow.availableFinal' : 'localAudioFlow.availableDuring') }}
        </p>
        <p v-else>
          {{ t('localAudioFlow.notYet') }}
        </p>
      </div>
      <p v-if="unselected">
        {{ t('localAudioFlow.notSelected', { count: unselected }) }}
      </p>
      <p>{{ displayBytes(job.imported_bytes) }} / {{ displayBytes(job.total_bytes) }}</p>
      <p v-if="job.offer_to_storage && job.imported">
        {{ t('localAudioImport.storageQueued') }}
      </p>
      <progress :value="job.imported + job.failed + job.canceled" :max="job.total" :aria-label="t('localAudioImport.heading')" />
      <p v-if="job.failed">
        {{ t('localAudioImport.failed', { count: job.failed }) }}
        <template v-if="job.last_error">
          · {{ t(`localAudioImport.failure.${job.last_error}`) }}
        </template>
      </p>
      <p v-if="job.canceled">
        {{ t('localAudioImport.skipped', { count: job.canceled }) }}
      </p>
      <div :class="$style.actions">
        <UiButton v-if="job.state === 'queued' || job.state === 'active'" variant="soft" :disabled="busy" @click="act('pause')">
          {{ t('localAudioImport.pause') }}
        </UiButton>
        <UiButton v-if="job.state === 'paused'" variant="primary" :disabled="busy" @click="act('resume')">
          {{ t('localAudioImport.resume') }}
        </UiButton>
        <UiButton v-if="job.state === 'queued' || job.state === 'active' || job.state === 'paused'" variant="ghost" :disabled="busy" @click="act('cancel')">
          {{ t('localAudioImport.cancel') }}
        </UiButton>
        <UiButton v-if="!job.stage && (job.state === 'finished' || job.state === 'canceled') && (job.failed || job.canceled)" variant="soft" :disabled="busy" @click="act('retry')">
          {{ t('localAudioImport.retry') }}
        </UiButton>
      </div>
    </template>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.summary h3 {
  @include type.text-heading(section);
}

.job {
  display: grid;
  gap: var(--space-sm);
  padding: var(--space-md);
  border: 1px solid var(--color-border);
  border-radius: var(--radius-md);
}

.summary {
  display: grid;
  gap: var(--space-xs);
}

.summary h3, .job p {
  margin: 0;
  color: var(--color-text-secondary);
}

.job progress {
  inline-size: 100%;
  accent-color: var(--color-accent);
}

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-sm);
}
</style>
