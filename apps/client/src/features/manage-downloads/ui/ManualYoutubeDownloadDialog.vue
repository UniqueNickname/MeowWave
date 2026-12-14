<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { DurationMismatch } from '../../../shared/platform/downloads'
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiField, UiModal } from '../../../shared/ui'
import { formatMismatchDuration } from '../model/formatMismatchDuration'
import { youtubeVideoId } from '../model/youtubeVideoId'

const props = defineProps<{ title: string; durationMismatch?: DurationMismatch; expectedDuration?: number | null; submitSource: (id: string) => boolean }>()
const emit = defineEmits<{ close: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const url = ref('')
const error = ref<'invalid' | 'stale'>()
const modal = ref<InstanceType<typeof UiModal>>()

function submit() {
  const id = youtubeVideoId(url.value)
  if (!id) {
    error.value = 'invalid'
    return
  }
  if (!props.submitSource(id)) {
    error.value = 'stale'
    return
  }
  emit('close')
}
</script>

<template>
  <UiModal ref="modal" aria-labelledby="manual-youtube-title" @close="emit('close')">
    <form :class="$style.form" novalidate @submit.prevent="submit">
      <h2 id="manual-youtube-title">{{ t('downloadManualYoutube') }}</h2>
      <p>{{ t('downloadManualYoutubeDescription', { title }) }}</p>
      <p v-if="durationMismatch">{{ t('downloadExpectedDuration', { expected: formatMismatchDuration(durationMismatch.expected_ms), tolerance: formatMismatchDuration(durationMismatch.tolerance_ms) }) }}</p>
      <p v-else-if="expectedDuration && expectedDuration > 0 && expectedDuration <= 1200000">{{ t('downloadExpectedMetadataDuration', { expected: formatMismatchDuration(expectedDuration) }) }}</p>
      <UiField id="manual-youtube-url" v-model="url" :label="t('downloadManualYoutubeUrl')" type="url" required :max-length="2048" />
      <p v-if="error" :class="$style.error" role="alert">
        {{ t(error === 'invalid' ? 'downloadManualYoutubeInvalid' : 'downloadManualYoutubeStale') }}
      </p>
      <div :class="$style.actions">
        <UiButton @click="modal?.dismiss()">{{ t('downloadManualYoutubeCancel') }}</UiButton>
        <UiButton id="confirm-manual-youtube" type="submit" variant="primary">{{ t('downloadManualYoutubeSubmit') }}</UiButton>
      </div>
    </form>
  </UiModal>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.form {
  display: grid;
  gap: var(--space-md);
}

h2 {
  margin: 0;

  @include type.text-style(section);
}

p {
  margin: 0;
  color: var(--color-text-secondary);
  overflow-wrap: anywhere;
}

.error {
  color: var(--color-error);
}

.actions {
  display: flex;
  justify-content: flex-end;
  flex-wrap: wrap;
  gap: var(--space-sm);
}
</style>
