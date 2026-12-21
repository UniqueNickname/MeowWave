<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { ArtistReleaseMerge, PreviewRelease } from '../model/useArtistReleaseMerge'
import { Disc3 } from '@lucide/vue'
import { useId } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiModal } from '../../../shared/ui'
import { releaseSource } from '../model/releaseSource'

const props = defineProps<{
  merge: ArtistReleaseMerge
  artwork: (url?: string | null) => string | undefined
  personalAvailable: boolean
}>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { pair, choices, blocker, personalMode, previewFailed, retained, loading, saving, error, close, retryPreview, confirm } = props.merge
const label = useId()

function kind(type?: string | null) {
  return t(type === 'single' ? 'releaseSingle' : type === 'ep' ? 'releaseEp' : type === 'album' ? 'trackListAlbum' : 'catalogRelease')
}

function provider(option: PreviewRelease) {
  const source = releaseSource(option.release_id, option.provider)
  return source ? t(`sources.names.${source}`) : undefined
}
function duration(ms: number) {
  const seconds = Math.round(ms / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}

function cover(option: PreviewRelease) {
  const previous = pair.value?.source.id === option.release_id ? pair.value?.source.artwork : pair.value?.target.artwork
  return previous ?? props.artwork(option.artwork)
}
</script>

<template>
  <UiModal v-if="pair" :open="true" :dismissible="!saving" :aria-labelledby="label" @close="close">
    <div :class="$style.dialog">
      <h2 :id="label">
        {{ t(personalMode ? 'releaseMergeVersionTitle' : 'releaseMergeTitle') }}
      </h2>
      <p v-if="loading" role="status">
        {{ t('releaseMergeChecking') }}
      </p>
      <p v-if="blocker" role="status">
        {{ t(blocker.kind === 'duration' ? 'releaseMergeDurationConflict' : 'releaseMergeEditionConflict') }}
      </p>
      <details v-if="blocker?.duration_differences.length" :open="blocker.duration_differences.length <= 4">
        <summary>{{ t('releaseMergeDurationDetails') }}</summary>
        <ul :class="$style.differences">
          <li v-for="row in blocker.duration_differences" :key="`${row.disc}:${row.position}`">
            <strong>{{ row.title }}</strong>
            <span v-for="(option, index) in choices" :key="option.release_id">
              {{ provider(option) ?? option.title }}: {{ duration(row.durations_ms[index]!) }}
            </span>
          </li>
        </ul>
      </details>
      <p v-if="error" role="alert">
        {{ t(error === 'preview' ? 'releaseMergePreviewFailed' : error === 'stale' ? 'releaseMergeStale' : error === 'personal' ? 'releaseMergePersonalFailed' : 'releaseMergeConfirmFailed') }}
      </p>
      <fieldset v-if="choices.length && (!previewFailed || personalAvailable)" :class="$style.choices" :disabled="saving || error === 'confirm' || error === 'stale'">
        <legend>{{ t(personalMode ? 'releaseMergeKeepVersion' : 'releaseMergeKeepTitle') }}</legend>
        <label v-for="option in choices" :key="option.release_id" :class="$style.choice">
          <input v-model="retained" type="radio" :name="label" :value="option.release_id">
          <span :class="$style.artwork">
            <img v-if="cover(option)" :src="cover(option)" alt="">
            <Disc3 v-else :size="20" aria-hidden="true" />
          </span>
          <span :class="$style.metadata">
            <strong>{{ option.title }}</strong>
            <span>{{ [kind(option.release_type), option.release_date, provider(option)].filter(Boolean).join(' · ') }}</span>
          </span>
        </label>
      </fieldset>
      <p v-if="personalMode && (!previewFailed || personalAvailable)" :class="$style.hint">
        {{ t(personalAvailable ? 'releaseMergePersonalHint' : 'releaseMergePersonalUnavailable') }}
      </p>
      <div :class="$style.actions">
        <UiButton variant="ghost" :disabled="saving" @click="close">
          {{ t('releaseMergeCancel') }}
        </UiButton>
        <UiButton v-if="error === 'stale'" variant="primary" :disabled="loading" @click="retryPreview">
          {{ t('releaseMergeRefresh') }}
        </UiButton>
        <UiButton v-else-if="previewFailed" :variant="personalAvailable ? 'ghost' : 'primary'" :disabled="saving" @click="retryPreview">
          {{ t('releaseMergeRefresh') }}
        </UiButton>
        <UiButton
          v-if="personalMode && (!previewFailed || personalAvailable)" variant="primary"
          :disabled="saving || !retained || !personalAvailable" @click="confirm"
        >
          {{ t(saving ? 'releaseMergePersonalSaving' : 'releaseMergePersonalConfirm') }}
        </UiButton>
        <UiButton v-else-if="!personalMode && error !== 'stale'" variant="primary" :disabled="loading || saving || !retained" @click="confirm">
          {{ t(saving ? 'releaseMergeSaving' : error === 'confirm' ? 'releaseMergeRetry' : 'releaseMergeConfirm') }}
        </UiButton>
      </div>
    </div>
  </UiModal>
</template>

<style module lang="scss">
.dialog {
  display: grid;
  gap: var(--space-md);
}

.dialog h2, .dialog p {
  margin: 0;
}

.choices {
  display: grid;
  min-inline-size: 0;
  gap: var(--space-xs);
  margin: 0;
  padding: 0;
  border: none;
}

.choice {
  display: grid;
  grid-template-columns: auto 3rem minmax(0, 1fr);
  gap: var(--space-sm);
  align-items: center;
  padding: var(--space-sm);
  border: var(--border-width) solid var(--color-panel-border);
  border-radius: var(--radius-control);
}

.choice:focus-within {
  border-color: var(--color-text-primary);
}

.artwork {
  display: grid;
  aspect-ratio: 1;
  overflow: hidden;
  place-items: center;
  border-radius: var(--radius-control);
  background: var(--color-field);
}

.artwork img {
  inline-size: 100%;
  block-size: 100%;
  object-fit: cover;
}

.metadata {
  display: grid;
  overflow-wrap: anywhere;
}

.metadata > span {
  color: var(--color-text-secondary);
}

.differences {
  display: grid;
  gap: var(--space-xs);
  padding-inline-start: var(--space-md);
  margin-block: var(--space-xs) 0;
  overflow-wrap: anywhere;
}

.differences li > span {
  display: block;
}

.hint, .differences li > span {
  color: var(--color-text-secondary);
}

.actions {
  display: flex;
  flex-wrap: wrap;
  justify-content: flex-end;
  gap: var(--space-xs);
}
</style>
