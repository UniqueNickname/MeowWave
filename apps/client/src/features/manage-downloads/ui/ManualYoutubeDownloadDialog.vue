<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { QueuedDownload } from '../../../shared/platform/downloads'
import { computed, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { readMusicSources } from '../../../shared/platform'
import { readDiscoveryRecording } from '../../../shared/platform/catalog'
import { openDownloadSpotifySearch, readDownloadSpotifyReference } from '../../../shared/platform/downloads'
import { UiButton, UiField, UiFileUpload, UiModal } from '../../../shared/ui'
import { vkAudioId } from '../model/vkAudioId'
import { youtubeVideoId } from '../model/youtubeVideoId'
import DurationSourceReview from './DurationSourceReview.vue'

const props = defineProps<{ title: string; item: QueuedDownload; submitSource: (id: string, ignoreDuration: boolean) => boolean; submitFile: (vkId?: string, spotifyUrl?: string) => Promise<boolean> }>()
const emit = defineEmits<{ close: []; queued: [operation: string] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
type SourceTab = 'link' | 'file' | 'spoti'
const source = ref<SourceTab>('link')
const url = ref('')
const spotifyUrl = ref('')
const allowSave = ref(false)
watch(spotifyUrl, () => { allowSave.value = false })
const spotiPreference = ref<{ enabled: boolean; first: boolean }>()
let tabTouched = false
const tabs = computed<SourceTab[]>(() => {
  if (!spotiPreference.value?.enabled) return ['link', 'file']
  return spotiPreference.value.first ? ['spoti', 'link', 'file'] : ['link', 'spoti', 'file']
})
const tabText = { link: 'downloadManualLinkTab', file: 'downloadManualFileTab', spoti: 'downloadManualSpotiTab' } as const
const ignoreDuration = ref(false)
const error = ref<keyof Messages>()
const importing = ref(false)
const reviewing = ref(false)
const busy = computed(() => importing.value || reviewing.value)
const modal = ref<InstanceType<typeof UiModal>>()

onMounted(async () => {
  try {
    const { policy, providers } = await readMusicSources()
    const spoti = policy.download.spotidownloader
    if (!spoti?.enabled || !providers.some(row => row.definition.id === 'spotidownloader')) return
    const best = Math.min(256, ...providers.flatMap(row => {
      const provider = row.definition.source
      if (!provider || !row.definition.windows.includes('download') || policy.download[provider]?.enabled === false) return []
      return [policy.download[provider]?.priority ?? 256]
    }))
    const first = (spoti.priority ?? 256) < best
    spotiPreference.value = { enabled: true, first }
    if (first && !tabTouched && !url.value && !ignoreDuration.value && !busy.value) source.value = 'spoti'
    const operation = props.item.operation_id
    const discoveryId = props.item.discovery_id
    const recordingId = props.item.recording_id ?? (discoveryId ? (await readDiscoveryRecording(discoveryId).catch(() => null))?.id : null)
    if (recordingId) {
      const stored = await readDownloadSpotifyReference(recordingId).catch(() => null)
      if (stored && props.item.operation_id === operation && !spotifyUrl.value && !busy.value) spotifyUrl.value = stored
    }
  } catch { /* A missing native settings capability leaves the opt-in hidden. */ }
})

function selectTab(tab: SourceTab) {
  tabTouched = true
  if (busy.value || source.value === tab) return
  source.value = tab
  error.value = undefined
}

function navigateTabs(event: KeyboardEvent) {
  if (busy.value || !['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return
  event.preventDefault()
  const order = tabs.value
  const index = order.indexOf(source.value)
  const tab = event.key === 'Home' ? order[0] : event.key === 'End' ? order.at(-1)
    : order[(index + (event.key === 'ArrowLeft' ? -1 : 1) + order.length) % order.length]
  if (!tab) return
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

async function searchSpotify() {
  if (busy.value) return
  const query = Array.from([props.item.artist, props.item.title, props.item.album].filter(Boolean).join(' ')).slice(0, 300).join('')
  error.value = undefined
  await openDownloadSpotifySearch(query).catch(() => { error.value = 'downloadManualSpotiSearchFailed' })
}

function submitSpoti() {
  if (!allowSave.value || !spotifyUrl.value.trim() || !spotiPreference.value?.enabled) return
  void attachFile(undefined, spotifyUrl.value.trim())
}

async function attachFile(vkId?: string, spotiUrl?: string) {
  if (busy.value || source.value !== (vkId ? 'link' : spotiUrl ? 'spoti' : 'file')) return
  importing.value = true
  error.value = undefined
  try {
    if (await props.submitFile(vkId, spotiUrl)) emit('close')
  } catch (reason) {
    const errors: Record<string, keyof Messages> = {
      EXTERNAL_SOURCE_MISSING: spotiUrl ? 'downloadManualSpotiInvalid' : 'downloadManualYoutubeInvalid',
      CRAWLORA_KEY_REQUIRED: 'crawloraKeyRequired',
      CRAWLORA_AUTH_FAILED: 'crawloraAuthFailed',
      CRAWLORA_RATE_LIMITED: 'crawloraRateLimited',
      DOWNLOAD_IDENTITY_MISMATCH: 'downloadMismatch',
      AUDIO_FORMAT_UNSUPPORTED: 'audioFormatUnsupported',
      DOWNLOAD_BUSY: 'downloadBusy',
      DOWNLOAD_SPOTI_UNTRUSTED_ORIGIN: 'downloadManualSpotiUntrustedOrigin',
      DOWNLOAD_SPOTI_NO_FILE: 'downloadManualSpotiNoFile',
      AUDIO_PROFILE_UNAVAILABLE: 'audioProfileUnavailable',
      AUDIO_LINK_STORAGE_UNAVAILABLE: 'audioLinkStorageUnavailable',
    }
    const fallback = vkId ? 'downloadManualVkFailed' : spotiUrl ? 'downloadManualSpotiFailed' : 'downloadManualFileFailed'
    const code = typeof reason === 'string' ? reason : reason instanceof Error ? reason.message : undefined
    error.value = code ? errors[code] ?? fallback : fallback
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
          v-for="tab in tabs" :id="`manual-source-${tab}-tab`" :key="tab"
          role="tab" :class="$style.tab" :aria-controls="`manual-source-${tab}-panel`"
          :aria-selected="source === tab" :tabindex="source === tab ? 0 : -1"
          :variant="source === tab ? 'primary' : 'soft'" :disabled="busy" @click="selectTab(tab)"
        >
          {{ t(tabText[tab]) }}
        </UiButton>
      </div>
      <form
        v-show="source === 'link'" id="manual-source-link-panel" role="tabpanel"
        aria-labelledby="manual-source-link-tab" :class="$style.form" novalidate @submit.prevent="submit"
      >
        <p>{{ t('downloadManualYoutubeDescription', { title }) }}</p>
        <DurationSourceReview v-if="item.source_key !== 'local-file:vk' && (['DOWNLOAD_IDENTITY_MISMATCH', 'DOWNLOAD_SOURCE_REVIEW_REQUIRED', 'EXTERNAL_PROVIDER_AUTHENTICATION_REQUIRED'].includes(item.error ?? '') || item.source_key === 'local-file:youtube')" :item="item" :disabled="busy" @busy="reviewing = $event" @queued="emit('queued', $event)" @select="selectCandidate" />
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
      <form
        v-if="spotiPreference?.enabled" v-show="source === 'spoti'"
        id="manual-source-spoti-panel" role="tabpanel" aria-labelledby="manual-source-spoti-tab"
        :class="$style.form" :aria-busy="importing" @submit.prevent="submitSpoti"
      >
        <p>{{ t('downloadManualSpotiDescription') }}</p>
        <UiField id="manual-spoti-url" v-model="spotifyUrl" :label="t('downloadManualSpotiUrl')" type="url" required :max-length="2048" :disabled="busy" />
        <div v-if="!spotifyUrl.trim()" :class="$style.actions">
          <UiButton id="manual-spoti-search" :disabled="busy" @click="searchSpotify">
            {{ t('downloadManualSpotiSearch') }}
          </UiButton>
        </div>
        <label :class="$style.checkbox">
          <input id="manual-spoti-permission" v-model="allowSave" type="checkbox" :disabled="busy">
          {{ t('downloadManualSpotiPermission') }}
        </label>
        <p v-if="importing && source === 'spoti'" role="status">
          {{ t('downloadManualSpotiWaiting') }}
        </p>
        <p v-if="error && source === 'spoti'" :class="$style.error" role="alert">
          {{ t(error) }}
        </p>
        <div :class="$style.actions">
          <UiButton :disabled="busy" @click="modal?.dismiss()">
            {{ t('downloadManualYoutubeCancel') }}
          </UiButton>
          <UiButton id="confirm-manual-spoti" type="submit" variant="primary" :disabled="busy || !allowSave || !spotifyUrl.trim()">
            {{ t('downloadManualSpotiOpen') }}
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
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-sm);
}

.tab {
  flex: 1 0 auto;
  padding-inline: var(--space-xs);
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
