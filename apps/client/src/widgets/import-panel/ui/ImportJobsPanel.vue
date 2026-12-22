<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { ImportJobPhase } from '../model/importJobTypes'
import { useI18n } from 'vue-i18n'
import { UiButton, UiPanel } from '../../../shared/ui'
import { useImportJobs } from '../model/importJobs'
import { checkedCount, preparingCount, readyCount } from '../model/importJobTypes'

const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const manager = useImportJobs()
const { jobs, openId, activeJobId, loading, storageFailed } = manager
const statusKeys: Record<ImportJobPhase, keyof Messages> = {
  queued: 'importJobQueued', running: 'importJobRunning', paused: 'importJobPaused',
  review: 'importJobReview', confirming: 'importJobConfirming', completed: 'importJobCompleted', error: 'importJobError',
}
</script>

<template>
  <UiPanel :class="$style.panel" aria-labelledby="import-jobs-heading">
    <div :class="$style.heading">
      <h2 id="import-jobs-heading">
        {{ t('importJobsHeading') }}
      </h2>
      <p>{{ t('importJobsHint') }}</p>
    </div>
    <p v-if="loading" role="status">
      {{ t('importWorking') }}
    </p>
    <div v-if="storageFailed" role="alert">
      <p>{{ t('importJobStorageFailed') }}</p>
      <UiButton @click="manager.retryStorage()">
        {{ t('importJobRetryStorage') }}
      </UiButton>
    </div>
    <p v-if="jobs.length >= 8">
      {{ t('importJobLimit') }}
    </p>
    <article v-for="job in jobs" :key="job.id" :class="$style.job">
      <div :class="$style.heading">
        <strong>{{ job.title }}</strong>
        <span>{{ t(statusKeys[job.phase]) }} · {{ t('importJobProgress', { checked: checkedCount(job), total: job.items.length }) }}</span>
        <progress v-if="!job.autoYandex || openId !== job.id" :value="checkedCount(job)" :max="job.items.length" :aria-label="t('importJobProgress', { checked: checkedCount(job), total: job.items.length })" />
        <span v-if="!job.autoYandex || openId !== job.id">{{ t('importReadyCount', { ready: readyCount(job), total: job.items.length }) }}</span>
        <span v-if="!job.autoYandex && preparingCount(job)">{{ t('importJobPreparingCount', { count: preparingCount(job) }) }}</span>
      </div>
      <div :class="$style.actions">
        <UiButton :variant="openId === job.id ? 'primary' : 'soft'" @click="openId = job.id">
          {{ t('importJobOpen') }}
        </UiButton>
        <UiButton v-if="job.phase === 'running' || job.phase === 'queued'" variant="ghost" @click="manager.pause(job)">
          {{ t('importJobPause') }}
        </UiButton>
        <UiButton v-else-if="job.phase === 'paused' || job.phase === 'error'" :disabled="activeJobId === job.id" @click="manager.resume(job)">
          {{ t('importJobResume') }}
        </UiButton>
        <UiButton v-if="activeJobId !== job.id && !['queued', 'running', 'confirming'].includes(job.phase) && (!job.confirmation || job.result)" variant="ghost" @click="manager.remove(job)">
          {{ t('importJobRemove') }}
        </UiButton>
      </div>
    </article>
  </UiPanel>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.panel, .heading {
  display: grid;
  gap: var(--space-sm);
}

.heading h2, .heading p {
  margin: 0;
}

.heading p, .heading span {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.job {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  align-items: center;
  gap: var(--space-md);
  padding-block: var(--space-sm);
  border-block-start: var(--border-width) solid var(--color-panel-border);
}

.job progress {
  inline-size: 100%;
  accent-color: var(--color-accent);
}

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs);
}

@media (width <= 720px) {
  .job {
    grid-template-columns: minmax(0, 1fr);
  }
}
</style>
