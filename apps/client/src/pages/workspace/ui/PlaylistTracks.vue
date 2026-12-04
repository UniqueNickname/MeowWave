<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type {Playlist, PlaylistItem} from '../../../shared/platform';
import { onMounted, onUnmounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { CatalogRow } from '../../../entities/catalog-entry'
import {   readPlaylistItems } from '../../../shared/platform'
import { UiButton } from '../../../shared/ui'

const props = defineProps<{ playlistId: string }>()
const emit = defineEmits<{ expired: []; refreshed: [playlist: Playlist] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const items = ref<PlaylistItem[]>([])
const cursor = ref<string | null>(null)
const version = ref<number | null>(null)
const loading = ref(false)
const error = ref<keyof Messages>()
let disposed = false

async function load(reset = false) {
  if (loading.value) return
  loading.value = true
  error.value = undefined
  try {
    const page = await readPlaylistItems(props.playlistId, reset ? null : version.value, reset ? null : cursor.value)
    if (disposed) return
    items.value = reset ? page.items : [...items.value, ...page.items]
    cursor.value = page.next_cursor
    version.value = page.playlist.revision
    emit('refreshed', page.playlist)
  } catch (reason) {
    if (disposed) return
    error.value = reason === 'SYNC_CONFLICT' ? 'playlistChanged' : 'playlistLoadError'
    if (reason === 'AUTH_SESSION_EXPIRED') emit('expired')
  } finally {
    loading.value = false
  }
}

onMounted(() => { void load(true) })
onUnmounted(() => { disposed = true })
</script>

<template>
  <section :class="$style.tracks" :aria-busy="loading" :aria-label="t('playlistContents')">
    <ol v-if="items.length">
      <li v-for="item in items" :key="item.id">
        <CatalogRow v-if="item.recording" :entry="{ kind: 'recording', recording: item.recording }" />
        <p v-else>
          {{ t('playlistTrackUnavailable') }}
        </p>
      </li>
    </ol>
    <p v-else-if="!loading && !error">
      {{ t('playlistEmpty') }}
    </p>
    <p v-if="loading" role="status">
      {{ t('playlistLoading') }}
    </p>
    <p v-if="error" role="alert">
      {{ t(error) }}
    </p>
    <UiButton v-if="cursor || error" variant="ghost" :disabled="loading" @click="load(Boolean(error))">
      {{ t(error ? 'authRetry' : 'catalogMore') }}
    </UiButton>
  </section>
</template>

<style module lang="scss">
.tracks {
  padding: clamp(1rem, 3vw, 2rem);
}

:where(.tracks) ol {
  list-style: none;
  padding: 0;
  margin: 0;
}

:where(.tracks) li + li {
  border-block-start: 1px solid var(--color-panel-border);
}

:where(.tracks) p {
  color: var(--color-text-secondary);
}
</style>
