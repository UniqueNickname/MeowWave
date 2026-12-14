<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiField, UiModal } from '../../../shared/ui'
import { youtubeVideoId } from '../model/youtubeVideoId'

const props = defineProps<{ title: string; submitSource: (id: string, ignoreDuration: boolean) => boolean }>()
const emit = defineEmits<{ close: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const url = ref('')
const ignoreDuration = ref(false)
const error = ref<'invalid' | 'stale'>()
const modal = ref<InstanceType<typeof UiModal>>()

function submit() {
  const id = youtubeVideoId(url.value)
  if (!id) {
    error.value = 'invalid'
    return
  }
  if (!props.submitSource(id, ignoreDuration.value)) {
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
      <UiField id="manual-youtube-url" v-model="url" :label="t('downloadManualYoutubeUrl')" type="url" required :max-length="2048" />
      <label :class="$style.checkbox">
        <input id="manual-youtube-ignore-duration" v-model="ignoreDuration" type="checkbox">
        {{ t('downloadManualYoutubeIgnoreDuration') }}
      </label>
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

.checkbox {
  display: flex;
  align-items: center;
  gap: var(--space-sm);
  color: var(--color-text-secondary);
  cursor: pointer;

  @include type.text-style(secondary);
}

.checkbox input {
  flex: none;
  margin: 0;
  accent-color: var(--color-accent);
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
