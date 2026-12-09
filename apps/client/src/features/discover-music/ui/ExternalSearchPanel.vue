<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { ExternalTrack } from '../../../shared/platform'
import { Play, Search } from '@lucide/vue'
import { onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { searchMusic } from '../../../shared/platform'
import { UiButton, UiPanel } from '../../../shared/ui'

const props = defineProps<{ query: string; audioBusy: boolean }>()
const emit = defineEmits<{ play: [track: ExternalTrack, authorized: boolean] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const results = ref<ExternalTrack[]>([])
const loading = ref(false)
const searched = ref(false)
const authorized = ref(false)
const error = ref<keyof Messages>()
let generation = 0

watch(() => props.query, () => {
  generation++
  results.value = []
  searched.value = false
  loading.value = false
  authorized.value = false
  error.value = undefined
})
onScopeDispose(() => { generation++ })

async function search() {
  const request = ++generation
  loading.value = true
  error.value = undefined
  results.value = []
  searched.value = false
  authorized.value = false
  try {
    const tracks = await searchMusic('youtube', props.query)
    if (request === generation) {
      results.value = tracks
      searched.value = true
    }
  } catch (reason) {
    if (request === generation) {
      error.value = reason === 'PROVIDER_UNAVAILABLE' ? 'musicProviderMissing'
        : reason === 'PROVIDER_TIMEOUT' ? 'musicProviderTimeout'
          : reason === 'DISCOVERY_BUSY' ? 'musicProviderBusy' : 'musicSearchFailed'
    }
  } finally {
    if (request === generation) loading.value = false
  }
}
</script>

<template>
  <UiPanel id="external-search" :class="$style.panel" :aria-busy="loading">
    <h2>{{ t('musicExternalSearch') }}</h2>
    <UiButton id="search-youtube" :disabled="loading" @click="search">
      <Search :size="18" aria-hidden="true" />
      {{ t('musicSearchYoutube') }}
    </UiButton>
    <p v-if="loading" role="status">
      {{ t('catalogLoading') }}
    </p>
    <p v-if="error" role="alert">
      {{ t(error) }}
    </p>
    <p v-else-if="searched && !results.length" role="status">
      {{ t('catalogNoMatches') }}
    </p>
    <template v-if="results.length">
      <label :class="$style.permission">
        <input id="external-audio-permission" v-model="authorized" type="checkbox">
        {{ t('musicPermissionRequired') }}
      </label>
      <p>{{ t('musicTemporaryNotice') }}</p>
      <ul :class="$style.results">
        <li v-for="track in results" :key="track.external_id">
          <div :class="$style.track">
            <strong>{{ track.title }}</strong>
            <span>{{ track.channel ?? 'YouTube' }}</span>
          </div>
          <UiButton
            variant="ghost"
            :disabled="!authorized || audioBusy"
            :aria-label="t('musicPlayExternal', { title: track.title })"
            @click="emit('play', track, authorized)"
          >
            <Play :size="18" aria-hidden="true" />
            {{ t('audioPlay') }}
          </UiButton>
        </li>
      </ul>
    </template>
  </UiPanel>
</template>

<style module lang="scss">
.panel {
  display: grid;
  gap: var(--space-sm);
  margin: var(--space-md);
}

.permission {
  display: flex;
  align-items: flex-start;
  gap: var(--space-xs);
}

.results {
  margin: 0;
  padding: 0;
  list-style: none;
}

.results li {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-sm);
  padding-block: var(--space-sm);
  border-block-start: 1px solid var(--color-panel-border);
}

.track {
  display: grid;
  min-inline-size: 0;
  overflow-wrap: anywhere;
}

.track span {
  color: var(--color-text-secondary);
}
</style>
