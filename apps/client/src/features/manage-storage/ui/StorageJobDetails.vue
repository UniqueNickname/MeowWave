<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { StorageQueue } from '../../../shared/platform'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'

defineProps<{ job: StorageQueue['items'][number], mutedClass: string }>()

const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const dateFormat = computed(() => new Intl.DateTimeFormat(locale.value, { dateStyle: 'short', timeStyle: 'short' }))

function diagnosticSource(provider: string) {
  if (provider === 'flacora' || provider === 'monochrome' || provider === 'khinsider' || provider === 'soulseek')
    return t('storageDiagnostics.desktopOnlySource', { provider: provider === 'soulseek' ? 'Soulseek' : t(`sources.names.${provider}`) })
  return t(`sources.names.${provider}`)
}
</script>

<template>
  <code>{{ t('storageDiagnostics.jobId') }}: {{ job.id }}</code>
  <code>{{ job.recording_id || job.release_id }}</code>
  <code v-if="job.error_code && !(job.status === 'running' && job.diagnostics?.local_state === 'transferring' && job.error_code === 'SOURCE_UNAVAILABLE')">{{ job.error_code }}</code>
  <p v-if="job.status === 'retry' && job.error_code !== 'WAITING_FOR_SOURCE' && job.next_attempt_at > 0">
    {{ t('storageDiagnostics.nextRetry', { time: dateFormat.format(job.next_attempt_at) }) }}
  </p>
  <template v-if="job.diagnostics && ['resolve', 'audio'].includes(job.kind)">
    <p>{{ t('storageDiagnostics.knownSources') }}: {{ job.diagnostics.known_sources.length ? job.diagnostics.known_sources.map(diagnosticSource).join(', ') : t('storageDiagnostics.noSources') }}</p>
    <p>{{ t('storageDiagnostics.sourceAttempts') }}</p>
    <p v-for="sample in job.diagnostics.source_attempts" :key="sample.provider">
      {{ diagnosticSource(sample.provider) }} · {{ t(`sources.stats.outcome.${sample.outcome}`) }} · {{ t('sources.stats.elapsed', { ms: sample.elapsed_ms }) }}
    </p>
    <p v-if="!job.diagnostics.source_attempts.length" :class="mutedClass">
      {{ t('storageDiagnostics.noAttempts') }}
    </p>
  </template>
</template>
