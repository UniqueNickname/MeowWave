<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidAcquisition, AndroidAudioSource } from '../../../shared/platform'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { androidSourceName } from '../model/androidSourcePresentation'

const props = defineProps<{ acquisition: AndroidAcquisition, detailed?: boolean }>()
const { t,locale } = useI18n<{message:Messages},AppLocale>({useScope:'global'})
const submission = computed(()=>props.acquisition.diagnostics?.submission)
const status = computed(()=>props.acquisition.diagnostics?.status)
const job = computed(()=>status.value?.job)
const jobState = computed(()=>status.value ? job.value?.status : submission.value?.status)
const stages:Record<string,string>={searching:'downloadStorageStage_searching',downloading:'downloadStorageStage_downloading',verifying:'downloadStorageStage_verifying',transferring:'downloadStorageStage_transferring'}
const labels:Record<string,string>={queued:'androidDownloads.states.queued',running:'androidDownloads.states.downloading',retry:'androidDownloads.states.retry',failed:'androidDownloads.states.failed',completed:'androidDownloads.states.ready',cancelled:'androidDownloads.states.canceled'}
function names(sources: AndroidAudioSource[] | null) {
  return sources === null ? t('androidSources.serverDefault') : sources.length ? sources.map(androidSourceName).join(' → ') : t('androidSources.storageOnly')
}
</script>

<template>
  <div :class="$style.diagnostics">
    <strong>{{ t(acquisition.storage_ready ? 'androidSources.readyCopy' : acquisition.accepted ? 'androidSources.accepted' : 'androidSources.pending') }}</strong>
    <template v-if="detailed">
      <span>{{ t('androidSources.requested',{sources:names(acquisition.requested_sources)}) }}</span>
      <span v-if="submission?.status">{{ t('androidSources.admitted',{sources:names(submission.source_preferences)}) }}</span>
    </template>
    <span v-if="!acquisition.storage_ready && job?.provider">{{ t('androidSources.currentProvider',{provider:androidSourceName(job.provider)}) }}</span>
    <span v-if="!acquisition.storage_ready && job?.stage">{{ t('androidSources.currentStage',{stage:stages[job.stage] ? t(stages[job.stage]) : job.stage}) }}</span>
    <span v-if="!acquisition.storage_ready && jobState">{{ t('androidSources.jobStatus',{status:labels[jobState] ? t(labels[jobState]) : jobState}) }}</span>
    <span v-else-if="!acquisition.storage_ready && acquisition.accepted">{{ t('androidSources.noJob') }}</span>
    <span v-if="!acquisition.storage_ready && job?.error_code">{{ job.error_code }}</span>
    <span v-if="detailed">{{ t('androidSources.lastChecked',{time:new Date(acquisition.updated_at).toLocaleString(locale)}) }}</span>
  </div>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.diagnostics {
  display: grid;
  min-inline-size: 0;
  gap: 3px;
  overflow-wrap: anywhere;
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.diagnostics strong {
  color: var(--color-text-primary);

  @include type.text-weight(semibold);
}
</style>
