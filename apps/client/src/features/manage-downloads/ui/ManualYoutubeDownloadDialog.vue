<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { QueuedDownload } from '../../../shared/platform/downloads'
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiField, UiModal } from '../../../shared/ui'
import { youtubeVideoId } from '../model/youtubeVideoId'
import DurationSourceReview from './DurationSourceReview.vue'

const props = defineProps<{ title: string; item: QueuedDownload; submitSource: (id: string, ignoreDuration: boolean) => boolean; submitFile: () => Promise<boolean> }>()
const emit = defineEmits<{ close: []; queued: [operation: string] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const url = ref('')
const ignoreDuration = ref(false)
const error = ref<keyof Messages>()
const importing = ref(false)
const modal = ref<InstanceType<typeof UiModal>>()

function submit() {
  if (importing.value) return
  const id = youtubeVideoId(url.value)
  if (!id) {
    error.value = 'downloadManualYoutubeInvalid'
    return
  }
  if (!props.submitSource(id, ignoreDuration.value)) {
    error.value = 'downloadManualYoutubeStale'
    return
  }
  emit('close')
}

async function attachFile() {
  if (importing.value) return
  importing.value = true
  error.value = undefined
  try {
    if (await props.submitFile()) emit('close')
  } catch (reason) {
    const errors: Record<string, keyof Messages> = {
      DOWNLOAD_IDENTITY_MISMATCH: 'downloadMismatch',
      AUDIO_FORMAT_UNSUPPORTED: 'audioFormatUnsupported',
      DOWNLOAD_BUSY: 'downloadBusy',
      AUDIO_PROFILE_UNAVAILABLE: 'audioProfileUnavailable',
      AUDIO_LINK_STORAGE_UNAVAILABLE: 'audioLinkStorageUnavailable',
    }
    error.value = typeof reason === 'string' ? errors[reason] ?? 'downloadManualFileFailed' : 'downloadManualFileFailed'
  } finally {
    importing.value = false
  }
}
</script>

<template>
  <UiModal ref="modal" aria-labelledby="manual-youtube-title" :dismissible="!importing" @close="emit('close')">
    <form :class="$style.form" novalidate @submit.prevent="submit">
      <h2 id="manual-youtube-title">{{ t('downloadManualSource') }}</h2>
      <p>{{ t('downloadManualYoutubeDescription', { title }) }}</p>
      <DurationSourceReview v-if="item.error === 'DOWNLOAD_IDENTITY_MISMATCH' || item.source_key === 'local-file:youtube'" :item="item" :disabled="importing" @queued="emit('queued', $event)" />
      <UiField id="manual-youtube-url" v-model="url" :label="t('downloadManualYoutubeUrl')" type="url" required :max-length="2048" />
      <label :class="$style.checkbox">
        <input id="manual-youtube-ignore-duration" v-model="ignoreDuration" type="checkbox">
        {{ t('downloadManualYoutubeIgnoreDuration') }}
      </label>
      <div :class="$style.file">
        <p>{{ t('downloadManualFileDescription') }}</p>
        <UiButton id="attach-manual-audio" :disabled="importing" @click="attachFile">
          {{ t(importing ? 'downloadManualFileImporting' : 'downloadManualFileAttach') }}
        </UiButton>
      </div>
      <p v-if="error" :class="$style.error" role="alert">
        {{ t(error) }}
      </p>
      <div :class="$style.actions">
        <UiButton :disabled="importing" @click="modal?.dismiss()">{{ t('downloadManualYoutubeCancel') }}</UiButton>
        <UiButton id="confirm-manual-youtube" type="submit" variant="primary" :disabled="importing">{{ t('downloadManualYoutubeSubmit') }}</UiButton>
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

.file {
  display: grid;
  gap: var(--space-sm);
  padding-block-start: var(--space-md);
  border-block-start: var(--border-width) solid var(--color-panel-border);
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
