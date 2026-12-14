<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { SpotifySnapshot } from '../../../shared/platform'
import { computed, onBeforeUnmount, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { spotifyItems } from '../../../features/import-collection'
import { readSpotifyPlaylist } from '../../../shared/platform'
import { UiButton, UiField, UiPanel } from '../../../shared/ui'
import ImportConfirmation from './ImportConfirmation.vue'

const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const url = ref('')
const busy = ref(false)
const error = ref<keyof Messages>()
const snapshot = ref<SpotifySnapshot>()
const mapped = computed(() => snapshot.value ? spotifyItems(snapshot.value) : null)
let active = true

async function loadPlaylist() {
  if (busy.value || !url.value.trim())
    return
  busy.value = true
  snapshot.value = undefined
  error.value = undefined
  try {
    const result = await readSpotifyPlaylist(url.value.trim())
    if (active)
      snapshot.value = result
  }
  catch (reason) {
    if (active) {
      error.value = reason === 'VALIDATION_FAILED'
        ? 'importSpotifyInvalidLink'
        : reason === 'SNAPSHOT_TOO_LARGE' ? 'importServerLimit' : 'importSpotifyUnavailable'
    }
  }
  finally {
    busy.value = false
  }
}

onBeforeUnmount(() => { active = false })
</script>

<template>
  <UiPanel :class="$style.panel" aria-labelledby="import-spotify-heading">
    <h2 id="import-spotify-heading">{{ t('importSpotifyTitle') }}</h2>
    <p>{{ t('importSpotifyHint') }}</p>
    <form :class="$style.panel" @submit.prevent="loadPlaylist">
      <UiField id="import-spotify-url" v-model="url" type="url" :max-length="4096" :label="t('importYandexPublic')" :disabled="busy" />
      <UiButton type="submit" :disabled="busy || !url.trim()">{{ t('importSpotifyPreview') }}</UiButton>
    </form>
    <p v-if="busy" role="status">{{ t('importWorking') }}</p>
    <p v-if="error" role="alert">{{ t(error) }}</p>
  </UiPanel>
  <template v-if="snapshot && mapped">
    <UiPanel :class="$style.panel">
      <p>{{ t('importSpotifySnapshot', { title: snapshot.title, count: mapped.items.length, omitted: snapshot.omitted }) }}</p>
      <p role="status">{{ t('importSpotifyPartial') }}</p>
    </UiPanel>
    <ImportConfirmation :key="snapshot.id" source="spotify" :items="mapped.items" :initial-title="snapshot.title" :source-albums="mapped.sourceAlbums" />
  </template>
</template>

<style module lang="scss">
.panel {
  display: grid;
  gap: var(--space-sm);
  justify-items: start;
}
</style>
