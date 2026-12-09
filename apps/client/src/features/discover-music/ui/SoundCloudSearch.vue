<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { SoundCloudTrack } from '../../../shared/platform'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { searchSoundCloud, soundCloudWidgetUrl } from '../../../shared/platform'
import { UiButton } from '../../../shared/ui'

const props = defineProps<{ query: string; disabled: boolean }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const tracks = ref<SoundCloudTrack[]>([])
const loading = ref(false)
const searched = ref(false)
const error = ref<keyof Messages>()
const selected = ref<SoundCloudTrack>()
const widget = computed(() => selected.value && soundCloudWidgetUrl(selected.value.permalink))
let generation = 0

function clear() {
  generation++
  tracks.value = []
  loading.value = false
  searched.value = false
  error.value = undefined
  selected.value = undefined
}

watch(() => props.query, clear)
onScopeDispose(clear)

async function search() {
  if (loading.value || props.disabled) return
  clear()
  const current = generation
  loading.value = true
  try {
    const results = await searchSoundCloud(props.query)
    if (generation !== current) return
    tracks.value = results.filter(track => soundCloudWidgetUrl(track.permalink))
    searched.value = true
  } catch (reason) {
    if (generation !== current) return
    error.value = reason === 'NOT_CONFIGURED' ? 'soundcloudNotConfigured'
      : reason === 'UNAUTHORIZED' ? 'soundcloudUnauthorized'
        : reason === 'RATE_LIMITED' ? 'soundcloudRateLimited'
          : reason === 'BUSY' ? 'musicProviderBusy'
            : reason === 'TIMEOUT' ? 'musicProviderTimeout' : 'musicSearchFailed'
  } finally {
    if (generation === current) loading.value = false
  }
}
</script>

<template>
  <section id="soundcloud-search" :class="$style.section" :aria-busy="loading">
    <h3>SoundCloud</h3>
    <UiButton id="search-soundcloud" :disabled="disabled || loading" @click="search">
      {{ t('musicSearchSoundCloud') }}
    </UiButton>
    <p>{{ t('soundcloudOnlineOnly') }}</p>
    <p v-if="loading" role="status">
      {{ t('catalogLoading') }}
    </p>
    <p v-if="error" role="alert">
      {{ t(error) }}
    </p>
    <p v-else-if="searched && !tracks.length" role="status">
      {{ t('catalogNoMatches') }}
    </p>
    <ul v-if="tracks.length" :class="$style.results">
      <li v-for="track in tracks" :key="track.permalink">
        <div :class="$style.track">
          <strong>{{ track.title }}</strong>
          <span>{{ track.uploader }} · SoundCloud</span>
        </div>
        <UiButton variant="ghost" :aria-label="t('musicPlayExternal', { title: track.title, provider: 'SoundCloud' })" @click="selected = track">
          {{ t('audioPlay') }}
        </UiButton>
      </li>
    </ul>
    <template v-if="widget && selected">
      <UiButton variant="ghost" @click="selected = undefined">
        {{ t('soundcloudClosePlayer') }}
      </UiButton>
      <iframe
        :key="widget"
        :src="widget"
        :title="t('musicPlayExternal', { title: selected.title, provider: 'SoundCloud' })"
        :class="$style.player"
        sandbox="allow-scripts allow-same-origin allow-popups"
        referrerpolicy="no-referrer"
      />
    </template>
  </section>
</template>

<style module lang="scss">
.section {
  display: grid;
  gap: var(--space-sm);
  padding-block-start: var(--space-md);
  border-block-start: 1px solid var(--color-panel-border);
}

.results {
  margin: 0;
  padding: 0;
  list-style: none;
}

.results li {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  justify-content: space-between;
  gap: var(--space-sm);
  padding-block: var(--space-sm);
}

.track {
  display: grid;
  overflow-wrap: anywhere;
}

.player {
  inline-size: 100%;
  block-size: 166px;
  border: 0;
}
</style>
