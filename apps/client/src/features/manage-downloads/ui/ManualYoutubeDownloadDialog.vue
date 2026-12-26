<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { QueuedDownload } from '../../../shared/platform/downloads'
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiField, UiFileUpload, UiModal } from '../../../shared/ui'
import { vkAudioId } from '../model/vkAudioId'
import { youtubeVideoId } from '../model/youtubeVideoId'
import DurationSourceReview from './DurationSourceReview.vue'

const props = defineProps<{ title: string; item: QueuedDownload; submitSource: (id: string, ignoreDuration: boolean) => boolean; submitFile: (vkId?: string) => Promise<boolean> }>()
const emit = defineEmits<{ close: []; queued: [operation: string] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
type SourceTab = 'link' | 'file'
const source = ref<SourceTab>('link')
const url = ref('')
const ignoreDuration = ref(false)
const error = ref<keyof Messages>()
const importing = ref(false)
const reviewing = ref(false)
const busy = computed(() => importing.value || reviewing.value)
const modal = ref<InstanceType<typeof UiModal>>()

function selectTab(tab: SourceTab) {
  if (busy.value || source.value === tab) return
  source.value = tab
  error.value = undefined
}

function navigateTabs(event: KeyboardEvent) {
  if (busy.value || !['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return
  event.preventDefault()
  const tab = event.key === 'Home' ? 'link' : event.key === 'End' ? 'file' : source.value === 'link' ? 'file' : 'link'
  selectTab(tab)
  const group = event.currentTarget as HTMLElement
  group.querySelector<HTMLButtonElement>(`#manual-source-${tab}-tab`)?.focus()
}

function selectCandidate(videoId: string) {
  url.value = `https://www.youtube.com/watch?v=${videoId}`
  ignoreDuration.value = false
  error.value = undefined
}

function submit() {
  if (busy.value || source.value !== 'link') return
  const vkId = vkAudioId(url.value)
  if (vkId) {
    void attachFile(vkId)
    return
  }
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

async function attachFile(vkId?: string) {
  if (busy.value || source.value !== (vkId ? 'link' : 'file')) return
  importing.value = true
  error.value = undefined
  try {
    if (await props.submitFile(vkId)) emit('close')
  } catch (reason) {
    const errors: Record<string, keyof Messages> = {
      CRAWLORA_KEY_REQUIRED: 'crawloraKeyRequired',
      CRAWLORA_AUTH_FAILED: 'crawloraAuthFailed',
      CRAWLORA_RATE_LIMITED: 'crawloraRateLimited',
      DOWNLOAD_IDENTITY_MISMATCH: 'downloadMismatch',
      AUDIO_FORMAT_UNSUPPORTED: 'audioFormatUnsupported',
      DOWNLOAD_BUSY: 'downloadBusy',
      AUDIO_PROFILE_UNAVAILABLE: 'audioProfileUnavailable',
      AUDIO_LINK_STORAGE_UNAVAILABLE: 'audioLinkStorageUnavailable',
    }
    const fallback = vkId ? 'downloadManualVkFailed' : 'downloadManualFileFailed'
    error.value = typeof reason === 'string' ? errors[reason] ?? fallback : fallback
  } finally {
    importing.value = false
  }
}
</script>

<template>
  <UiModal ref="modal" aria-labelledby="manual-youtube-title" :dismissible="!busy" @close="emit('close')">
    <div :class="$style.form">
      <h2 id="manual-youtube-title">
        {{ t('downloadManualSource') }}
      </h2>
      <div :class="$style.tabs" role="tablist" :aria-label="t('downloadManualSource')" @keydown="navigateTabs">
        <UiButton
          id="manual-source-link-tab" role="tab" aria-controls="manual-source-link-panel"
          :aria-selected="source === 'link'" :tabindex="source === 'link' ? 0 : -1"
          :variant="source === 'link' ? 'primary' : 'soft'" :disabled="busy" @click="selectTab('link')"
        >
          {{ t('downloadManualLinkTab') }}
        </UiButton>
        <UiButton
          id="manual-source-file-tab" role="tab" aria-controls="manual-source-file-panel"
          :aria-selected="source === 'file'" :tabindex="source === 'file' ? 0 : -1"
          :variant="source === 'file' ? 'primary' : 'soft'" :disabled="busy" @click="selectTab('file')"
        >
          {{ t('downloadManualFileTab') }}
        </UiButton>
      </div>
      <form
        v-show="source === 'link'" id="manual-source-link-panel" role="tabpanel"
        aria-labelledby="manual-source-link-tab" :class="$style.form" novalidate @submit.prevent="submit"
      >
        <p>{{ t('downloadManualYoutubeDescription', { title }) }}</p>
        <DurationSourceReview v-if="item.source_key !== 'local-file:vk' && (['DOWNLOAD_IDENTITY_MISMATCH', 'DOWNLOAD_SOURCE_REVIEW_REQUIRED', 'EXTERNAL_PROVIDER_AUTHENTICATION_REQUIRED', 'MONOCHROME_AUTH_REQUIRED'].includes(item.error ?? '') || item.source_key === 'local-file:youtube')" :item="item" :disabled="busy" @busy="reviewing = $event" @queued="emit('queued', $event)" @select="selectCandidate" />
        <UiField id="manual-youtube-url" v-model="url" :label="t('downloadManualYoutubeUrl')" type="url" required :max-length="2048" />
        <label v-if="!vkAudioId(url)" :class="$style.checkbox">
          <input id="manual-youtube-ignore-duration" v-model="ignoreDuration" type="checkbox" :disabled="busy">
          {{ t('downloadManualYoutubeIgnoreDuration') }}
        </label>
        <p v-if="error && source === 'link'" :class="$style.error" role="alert">
          {{ t(error) }}
        </p>
        <div :class="$style.actions">
          <UiButton :disabled="busy" @click="modal?.dismiss()">
            {{ t('downloadManualYoutubeCancel') }}
          </UiButton>
          <UiButton id="confirm-manual-youtube" type="submit" variant="primary" :disabled="busy">
            {{ t('downloadManualYoutubeSubmit') }}
          </UiButton>
        </div>
      </form>
      <div
        v-show="source === 'file'" id="manual-source-file-panel" role="tabpanel"
        aria-labelledby="manual-source-file-tab" :aria-busy="importing" :class="$style.form"
      >
        <p>{{ t('downloadManualFileDescription', { title }) }}</p>
        <UiFileUpload
          id="manual-audio-upload" :title="t(importing ? 'downloadManualFileImporting' : 'downloadManualFileAttach')"
          :hint="t('downloadManualFilePickHint')" :formats="t('downloadManualFileFormats')"
          :disabled="busy" pick-only @pick="attachFile()"
        />
        <p v-if="error && source === 'file'" :class="$style.error" role="alert">
          {{ t(error) }}
        </p>
        <div :class="$style.actions">
          <UiButton :disabled="busy" @click="modal?.dismiss()">
            {{ t('downloadManualYoutubeCancel') }}
          </UiButton>
        </div>
      </div>
    </div>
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

.tabs {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: var(--space-sm);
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
