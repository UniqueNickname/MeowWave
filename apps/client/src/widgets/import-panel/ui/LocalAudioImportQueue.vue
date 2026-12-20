<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AudioImportAction, AudioImportJob } from '../../../shared/platform'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { localAudioScan } from '../../../shared/platform'
import { UiButton } from '../../../shared/ui'

const props = defineProps<{ start?: { id: string; revision: number; offer_to_storage: boolean } }>()
const emit = defineEmits<{ busy: [boolean] }>()
const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const job = ref<AudioImportJob>()
const busy = ref(false)
const error = ref(false)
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
    if (!disposed && token === statusToken && result.kind === 'import_status')
      job.value = result.job ?? undefined
  } catch {
    if (!disposed && job.value) error.value = true
  } finally {
    if (token === statusToken) schedule()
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
    if (!disposed) job.value = result.job
  } catch {
    if (!disposed) { error.value = true; await refresh() }
  } finally {
    busy.value = false
    schedule()
  }
}
watch(() => props.start, (request) => { if (request) void act(request) })
watch(inFlight, value => emit('busy', value), { immediate: true })
onScopeDispose(() => { disposed = true; stopPolling() })
void refresh()
</script>

<template>
  <section v-if="job || error" :class="$style.job" :aria-label="t('localAudioImport.heading')">
    <strong>{{ t('localAudioImport.heading') }}</strong>
    <p v-if="error" role="alert">
      {{ t('localAudioImport.error') }}
    </p>
    <template v-if="job">
      <p role="status">
        {{ t(`localAudioImport.state.${job.stage ?? job.state}`) }}
        · {{ t('localAudioImport.progress', { count: job.imported, total: job.total }) }}
        · {{ displayBytes(job.imported_bytes) }} / {{ displayBytes(job.total_bytes) }}
      </p>
      <p v-if="job.offer_to_storage && job.imported">
        {{ t('localAudioImport.storageQueued') }}
      </p>
      <progress :value="job.imported" :max="job.total" :aria-label="t('localAudioImport.heading')" />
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
.job {
  display: grid;
  gap: var(--space-sm);
  padding: var(--space-md);
  border: 1px solid var(--color-border);
  border-radius: var(--radius-md);
}

.job p {
  margin: 0;
  color: var(--color-text-secondary);
}

.job progress {
  inline-size: 100%;
}

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-sm);
}
</style>
