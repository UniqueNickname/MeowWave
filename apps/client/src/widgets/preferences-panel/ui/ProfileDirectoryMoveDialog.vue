<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { DirectoryProgress } from '../../../shared/platform/downloads'
import { CheckCircle, FolderInput } from '@lucide/vue'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiModal } from '../../../shared/ui'

const props = defineProps<{
  progress: DirectoryProgress
  ready: boolean
  busy: boolean
  restarting: boolean
  error: string
  source?: string
  target?: string
}>()
defineEmits<{ restart: [], cancel: [], close: [] }>()
const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const percent = computed(() => props.progress.bytes_total > 0
  ? Math.min(100, Math.floor(100 * props.progress.bytes_done / props.progress.bytes_total))
  : props.progress.files_total > 0 ? Math.min(100, Math.floor(100 * props.progress.files_done / props.progress.files_total)) : 0)
const copying = computed(() => props.progress.phase === 'copying' && !props.ready && !props.restarting && !props.error)
const label = computed(() => props.error ? t('autoDownloadMigrationFailed')
  : props.ready ? t('autoDownloadMigrationPending')
    : props.restarting || props.progress.phase === 'finishing' ? t('autoDownloadMoveFinishing')
      : copying.value ? t('autoDownloadMoveCopying')
        : props.progress.phase === 'verifying' ? t('autoDownloadMoveVerifying')
          : t('autoDownloadMovePreparing'))
function formatBytes(bytes: number) {
  return new Intl.NumberFormat(locale.value, { maximumFractionDigits: 2 }).format(bytes / 1000000000)
}
</script>

<template>
  <UiModal :class="$style.dialog" blur :dismissible="false" aria-labelledby="profile-move-title" size="wide">
    <div :class="$style.content">
      <div :class="$style.heading">
        <span :class="$style.icon" aria-hidden="true"><CheckCircle v-if="ready" :size="28" /><FolderInput v-else :size="28" /></span>
        <h2 id="profile-move-title">
          {{ t('autoDownloadMoveTitle') }}
        </h2>
      </div>
      <p role="status" :class="$style.status">
        {{ label }}
      </p>
      <div v-if="source || target" :class="$style.paths">
        <span v-if="source">{{ t('autoDownloadProfileFolder') }}</span>
        <code v-if="source">{{ source }}</code>
        <span v-if="target">{{ t('autoDownloadMoveDestination') }}</span>
        <code v-if="target">{{ target }}</code>
      </div>
      <template v-if="!error">
        <div :class="$style['progress-row']">
          <progress id="profile-move-progress" :class="$style.progress" :value="ready ? 100 : copying ? percent : undefined" max="100" :aria-label="t('autoDownloadMoveTitle')" />
          <strong v-if="ready || copying">{{ ready ? 100 : percent }}%</strong>
        </div>
        <p v-if="copying || ready" :class="$style.stats">
          {{ t('autoDownloadMoveFiles', { done: progress.files_done, total: progress.files_total }) }} ·
          {{ t('autoDownloadMoveBytes', { done: formatBytes(progress.bytes_done), total: formatBytes(progress.bytes_total) }) }}
        </p>
        <p :class="$style.hint">
          {{ t(ready ? 'autoDownloadMoveReadyHint' : 'autoDownloadMoveKeepOpen') }}
        </p>
      </template>
      <p v-else id="profile-move-error" :class="$style.error" role="alert">
        {{ error }}
      </p>
      <div :class="$style.actions">
        <template v-if="ready && !error">
          <UiButton id="cancel-directory-migration" :disabled="busy" @click="$emit('cancel')">
            {{ t('autoDownloadCancelMove') }}
          </UiButton>
          <UiButton id="restart-directory-migration" variant="primary" :disabled="busy" @click="$emit('restart')">
            {{ t('autoDownloadRestart') }}
          </UiButton>
        </template>
        <UiButton v-else-if="error && !busy" id="close-profile-move-error" @click="ready ? $emit('cancel') : $emit('close')">
          {{ t('autoDownloadMoveClose') }}
        </UiButton>
      </div>
    </div>
  </UiModal>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.content, .paths {
  display: grid;
  gap: var(--space-md);
}

.content h2, .status, .stats, .hint, .error {
  margin: 0;
}

.paths {
  gap: var(--space-xs);
  padding: var(--space-md);
  border-radius: var(--radius-control);
  background: var(--color-field);
}

.paths span, .hint, .stats {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.paths code {
  overflow-wrap: anywhere;
  color: var(--color-text-primary);
}

.progress-row {
  display: flex;
  align-items: center;
  gap: var(--space-md);
}

.progress {
  appearance: none;
  flex: 1;
  inline-size: 100%;
  block-size: 0.65rem;
  overflow: hidden;
  border: 0;
  border-radius: var(--radius-pill);
  background: var(--color-field);
  color: var(--color-accent);
}

.progress::-webkit-progress-bar {
  background: var(--color-field);
}

.progress::-webkit-progress-value {
  border-radius: var(--radius-pill);
  background: var(--color-accent);
}

.progress:indeterminate {
  background: linear-gradient(90deg, var(--color-hover), var(--color-accent), var(--color-hover));
  background-size: 200% 100%;
  animation: moving 1.6s linear infinite;
}

@keyframes moving {
  from {
    background-position: 100% 0;
  }

  to {
    background-position: -100% 0;
  }
}

@media (prefers-reduced-motion: reduce) {
  .progress:indeterminate {
    animation: none;
  }
}

.actions {
  display: flex;
  flex-wrap: wrap;
  justify-content: flex-end;
  gap: var(--space-sm);
}

.error {
  color: var(--color-error);
}

.heading {
  display: flex;
  align-items: center;
  gap: var(--space-md);
}

.icon {
  display: grid;
  place-items: center;
  flex: none;
  inline-size: 56px;
  block-size: 56px;
  border-radius: var(--radius-control);
  background: var(--color-field);
  color: var(--color-accent);
}

:global(:root[data-ambient-desktop]) .dialog {
  inline-size: min(668px, calc(100% - 2rem));
  padding: 28px;
}

:global(:root[data-ambient-desktop]) .paths {
  grid-template-columns: minmax(0, 1fr);
  border: 1px solid var(--color-panel-border);
  padding: 16px;
}
</style>
