<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { Playlist, PlaylistItem } from '../../../shared/platform'
import { X } from '@lucide/vue'
import { onMounted, onUnmounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { CatalogRow } from '../../../entities/catalog-entry'
import { readPlaylistItems, removePlaylistItem } from '../../../shared/platform'
import { UiButton } from '../../../shared/ui'

const props = defineProps<{ playlistId: string }>()
const emit = defineEmits<{ expired: []; refreshed: [playlist: Playlist] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const items = ref<PlaylistItem[]>([])
const cursor = ref<string | null>(null)
const version = ref<number | null>(null)
const loading = ref(false)
const error = ref<keyof Messages>()
const removeError = ref<keyof Messages>()
const removing = ref(false)
const pending = new Map<string, { key: string, version: number }>()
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

async function remove(itemId: string) {
  if (loading.value || removing.value || version.value === null) return
  const operation = pending.get(itemId) ?? { key: crypto.randomUUID(), version: version.value }
  pending.set(itemId, operation)
  removing.value = true
  removeError.value = undefined
  try {
    const playlist = await removePlaylistItem(props.playlistId, operation.key, itemId, operation.version)
    if (disposed) return
    pending.delete(itemId)
    items.value = items.value.filter(item => item.id !== itemId)
    emit('refreshed', playlist)
    await load(true)
  } catch (reason) {
    if (disposed) return
    if (reason === 'SYNC_CONFLICT') {
      pending.delete(itemId)
      removeError.value = 'playlistChanged'
      await load(true)
    } else {
      removeError.value = 'playlistRemoveError'
      if (reason === 'AUTH_SESSION_EXPIRED') emit('expired')
    }
  } finally {
    removing.value = false
  }
}

onMounted(() => { void load(true) })
onUnmounted(() => { disposed = true })
</script>

<template>
  <section :class="$style.tracks" :aria-busy="loading || removing" :aria-label="t('playlistContents')">
    <ol v-if="items.length">
      <li v-for="item in items" :key="item.id">
        <CatalogRow v-if="item.recording" :entry="{ kind: 'recording', recording: item.recording }" />
        <p v-else>
          {{ t('playlistTrackUnavailable') }}
        </p>
        <UiButton
          variant="ghost" :disabled="loading || removing || Boolean(error)"
          :aria-label="t('playlistRemoveTrack', { title: item.recording?.title ?? t('playlistTrackUnavailable') })"
          @click="remove(item.id)"
        >
          <X :size="18" aria-hidden="true" />
        </UiButton>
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
    <p v-if="removeError" role="alert">
      {{ t(removeError) }}
    </p>
    <UiButton v-if="cursor || error" variant="ghost" :disabled="loading || removing" @click="load(Boolean(error))">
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

:where(.tracks) li {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  align-items: center;
  gap: var(--space-sm);
}

:where(.tracks) li + li {
  border-block-start: 1px solid var(--color-panel-border);
}

:where(.tracks) p {
  color: var(--color-text-secondary);
}
</style>
