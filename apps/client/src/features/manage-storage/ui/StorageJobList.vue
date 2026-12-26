<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { StorageQueue } from '../../../shared/platform'
import { useI18n } from 'vue-i18n'
import { UiButton, UiDisclosure } from '../../../shared/ui'
import StorageJobDetails from './StorageJobDetails.vue'

defineProps<{ jobs: StorageQueue['items'], disabled: boolean, classes: Record<string, string> }>()
const emit = defineEmits<{ retry: [id: string], remove: [id: string] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })

function waitingForSource(job: StorageQueue['items'][number]) {
  return job.status === 'retry' && job.error_code === 'WAITING_FOR_SOURCE'
}

function jobStatus(job: StorageQueue['items'][number]) {
  if (waitingForSource(job)) return t('storageWaitingForSource')
  const status = job.status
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

function failureLabel(code: string): string {
  switch (code) {
    case 'PERMISSION_DENIED': return t('storagePermissionDenied')
    case 'IO_ERROR': return t('storageIoError')
    case 'DATABASE_ERROR': return t('storageDatabaseError')
    case 'SOURCE_UNAVAILABLE': return t('storageDiagnostics.sourceUnavailable')
    case 'INVALID_MEDIA': return t('storageDiagnostics.invalidMedia')
    case 'NO_BETTER_QUALITY': return t('storageDiagnostics.noBetterQuality')
    case 'NETWORK': return t('storageDiagnostics.network')
    case 'DISK_FULL': return t('storageDiagnostics.diskFull')
    case 'LEASE_EXPIRED': return t('storageDiagnostics.leaseExpired')
    case 'RIGHTS_UNVERIFIED': return t('storageDiagnostics.rights')
    case 'INTERNAL': return t('storageDiagnostics.internal')
    case 'OWNER_CANCELLED': return t('storageCancelled')
    case 'CACHE_REQUEST_CANCELLED': return t('storageCancelled')
    default: return code
  }
}
</script>

<template>
  <ul :class="classes.items">
    <li v-for="job in jobs" :key="job.id">
      <div :class="classes.row">
        <strong :class="classes.copy">{{ job.title || t('storageUnknownTarget') }}</strong>
        <span :class="classes.status">{{ jobStatus(job) }}</span>
      </div>
      <p :class="classes.muted">
        {{ job.quality_profile === 'playback' ? t('storageOnlineCacheJob') : jobKind(job.kind) }}
        <template v-if="job.local_import || ['transferring', 'transferred', 'transfer_failed'].includes(job.diagnostics?.local_state ?? '')">
          · {{ t('storageLocalImport') }}
        </template>
        <template v-else-if="job.kind === 'resolve'">
          · {{ t('storageResolve') }}
        </template>
        · {{ t('storageAttempts', { count: job.attempt }) }}
      </p>
      <p v-if="job.diagnostics && ['queued', 'running', 'retry', 'failed'].includes(job.status)" :class="classes.muted">
        {{ job.kind === 'artwork' && ['client_online', 'client_offline', 'no_reported_copy'].includes(job.diagnostics.local_state) ? t(`storageDiagnostics.artwork.${job.diagnostics.local_state}`) : t(`storageDiagnostics.local.${job.diagnostics.local_state}`) }}
        <template v-if="job.diagnostics.local_reason">
          · {{ t(`storageDiagnostics.reason.${job.diagnostics.local_reason}`) }}
        </template>
      </p>
      <p v-if="waitingForSource(job)" :class="classes.muted">
        {{ t('storageWaitingForSourceHint') }}
      </p>
      <p v-else-if="job.error_code && !(job.status === 'running' && job.diagnostics?.local_state === 'transferring' && job.error_code === 'SOURCE_UNAVAILABLE')" :class="classes.error">
        {{ job.diagnostics?.local_state === 'transfer_failed' && job.error_code === 'SOURCE_UNAVAILABLE' ? t('storageDiagnostics.local.transfer_failed') : failureLabel(job.error_code) }}
      </p>
      <p v-if="job.error_code === 'SOURCE_UNAVAILABLE' && job.diagnostics?.known_sources.length === 1 && job.diagnostics.known_sources[0] === 'flacora' && job.diagnostics.local_state !== 'transferring'" :class="classes.muted">
        {{ t('storageDiagnostics.flacoraLocal') }}
      </p>
      <div :class="classes.actions">
        <UiButton v-if="waitingForSource(job) || job.status === 'failed' || (job.status === 'cancelled' && ['OWNER_CANCELLED', 'CACHE_REQUEST_CANCELLED'].includes(job.error_code ?? ''))" variant="ghost" :disabled="disabled" @click="emit('retry', job.id)">
          {{ t('storageRetryJob') }}
        </UiButton>
        <UiButton v-if="['queued', 'running', 'retry', 'failed'].includes(job.status)" variant="ghost" :disabled="disabled" @click="emit('remove', job.id)">
          {{ t('storageRemoveJob') }}
        </UiButton>
      </div>
      <UiDisclosure :label="t('storageTechnical')" :class="classes.details" compact>
        <StorageJobDetails :job="job" :muted-class="classes.muted" />
      </UiDisclosure>
    </li>
  </ul>
</template>
