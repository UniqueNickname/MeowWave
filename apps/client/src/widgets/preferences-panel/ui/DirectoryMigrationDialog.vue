<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { DirectoryProgress } from '../../../shared/platform/downloads'
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { launchConfetti, UiButton, UiModal } from '../../../shared/ui'

const props = defineProps<{
  state: 'moving' | 'done' | 'warning' | 'error'
  progress?: DirectoryProgress
  source: string
  target: string
  error: string
}>()
const emit = defineEmits<{ close: [] }>()
const modal = ref<InstanceType<typeof UiModal>>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const percent = computed(() => {
  if (!props.progress || !props.progress.bytes_total) return undefined
  return Math.min(100, Math.floor(props.progress.bytes_done / props.progress.bytes_total * 100))
})
function close() {
  const success = props.state === 'done'
  emit('close')
  if (success) launchConfetti()
}
</script>

<template>
  <UiModal
    ref="modal"
    :dismissible="state !== 'moving'"
    :blur="state === 'moving'"
    aria-labelledby="directory-migration-title"
    @close="close"
  >
    <div :class="$style.content">
      <h2 id="directory-migration-title">
        {{ t(state === 'moving' ? 'autoDownloadMigrationTitle' : state === 'done' ? 'autoDownloadMigrationDone' : state === 'warning' ? 'autoDownloadMigrationWarning' : 'autoDownloadMigrationErrorTitle') }}
      </h2>
      <template v-if="state === 'moving'">
        <p>{{ t('autoDownloadMigrationDescription') }}</p>
        <div :class="$style.paths">
          <span>{{ t('autoDownloadMigrationFrom') }}</span>
          <code>{{ source }}</code>
          <span>{{ t('autoDownloadMigrationTo') }}</span>
          <code>{{ target }}</code>
        </div>
        <progress :value="percent" max="100" :aria-label="t('autoDownloadMigrationTitle')" />
        <p role="status" :class="$style.status">
          {{ progress?.phase === 'finishing' ? t('autoDownloadMigrationFinishing') : progress ? t('autoDownloadMigrationProgress', { done: progress.files_done, total: progress.files_total, percent: percent ?? 0 }) : t('autoDownloadMigrationPreparing') }}
        </p>
      </template>
      <template v-else>
        <p role="status">
          {{ state === 'error' ? error : t(state === 'warning' ? 'autoDownloadMigrationWarningDescription' : 'autoDownloadMigrationDoneDescription') }}
        </p>
        <code>{{ state === 'error' ? source : target }}</code>
        <code v-if="state === 'warning'">{{ source }}</code>
        <div :class="$style.actions">
          <UiButton id="close-directory-migration" variant="primary" autofocus @click="modal?.dismiss()">
            {{ t('close') }}
          </UiButton>
        </div>
      </template>
    </div>
  </UiModal>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.content {
  display: grid;
  gap: var(--space-md);
}

.content h2, .content p {
  margin: 0;
}

.content h2 {
  @include type.text-style(section);
}

.content p, .paths span {
  color: var(--color-text-secondary);
}

.paths {
  display: grid;
  gap: var(--space-xs);
}

.content code {
  overflow-wrap: anywhere;
  color: var(--color-text-primary);
  padding: var(--space-sm);
  border-radius: var(--radius-control);
  background: var(--color-field);
}

.content progress {
  inline-size: 100%;
  accent-color: var(--color-accent);
}

.status {
  @include type.text-style(secondary);
}

.actions {
  display: flex;
  justify-content: flex-end;
}
</style>
