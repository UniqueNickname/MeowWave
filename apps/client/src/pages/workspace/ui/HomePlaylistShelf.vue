<script setup lang="ts">
import type { usePlaylists } from '../../../features/manage-playlists'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { Playlist } from '../../../shared/platform'
import { Heart, ListMusic, Plus } from '@lucide/vue'
import { computed, nextTick, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiAlbumCard, UiButton, UiField, UiMediaGrid, UiMediaSlider } from '../../../shared/ui'

const props = defineProps<{ playlists: ReturnType<typeof usePlaylists>; manage?: boolean; query?: string; artwork?: (id: string) => string | null }>()
defineEmits<{ openPlaylist: [playlist: Playlist]; openLikedTracks: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { items, cached, load, loading, cursor, loadFailed, create, creating, createFailed } = props.playlists
const visible = computed(() => items.value.filter(item => !props.query?.trim() || item.title.toLocaleLowerCase().includes(props.query.trim().toLocaleLowerCase())))
watch([() => props.manage, () => props.query, cursor, loading, loadFailed], ([manage, query, next, busy, failed]) => {
  if (manage && query?.trim() && next && !busy && !failed) void load()
})
const formOpen = ref(false)
const title = ref('')
const shelf = ref<HTMLElement>()

async function showForm() {
  formOpen.value = true
  await nextTick()
  shelf.value?.querySelector<HTMLInputElement>('#playlist-title')?.focus()
}

async function submitPlaylist() {
  if (await create(title.value)) {
    title.value = ''
    formOpen.value = false
    await nextTick()
    shelf.value?.querySelector<HTMLElement>('#library-new-playlist')?.focus()
  }
}
</script>

<template>
  <div ref="shelf" :class="$style.shelf">
    <form v-if="manage && formOpen" id="library-create-playlist" :class="$style.form" @submit.prevent="submitPlaylist">
      <UiField
        id="playlist-title" v-model="title" :label="t('playlistName')"
        :max-length="200" :disabled="creating" required
      />
      <div :class="$style.actions">
        <UiButton type="submit" :disabled="creating || !title.trim()">
          {{ t('playlistSave') }}
        </UiButton>
        <UiButton variant="ghost" :disabled="creating" @click="formOpen = false">
          {{ t('playlistCancel') }}
        </UiButton>
      </div>
      <p v-if="createFailed" role="alert">
        {{ t('playlistCreateError') }}
      </p>
    </form>
    <div v-if="manage && cached" :class="$style.actions">
      <span role="status">{{ t('playlistCached') }}</span>
      <UiButton id="library-reload-playlists" variant="ghost" :disabled="loading" @click="load(true)">
        {{ t('playlistReload') }}
      </UiButton>
    </div>
    <div v-if="manage && !formOpen" :class="$style['create-action']">
      <UiButton id="library-new-playlist" variant="ghost" @click="showForm">
        <Plus :size="16" aria-hidden="true" /> {{ t('playlistCreate') }}
      </UiButton>
    </div>
    <component
      :is="manage ? UiMediaGrid : UiMediaSlider" :title="t('libraryPlaylists')"
      v-bind="manage ? { count: visible.length + 1 } : { previousLabel: t('carouselPrevious'), nextLabel: t('carouselNext') }"
    >
      <UiAlbumCard :title="t('libraryLikedTracks')" @open="$emit('openLikedTracks')">
        <template #fallback><Heart :size="36" aria-hidden="true" /></template>
      </UiAlbumCard>
      <UiAlbumCard
        v-for="playlist in visible" :key="playlist.id" :title="playlist.title" :artwork="artwork?.(playlist.id)"
        :subtitle="playlist.creation_status ? t(playlist.creation_status === 'pending' ? 'playlistCreationPending' : 'playlistCreationConflict') : t('playlistItemCount', { count: playlist.item_count })"
        @open="$emit('openPlaylist', playlist)"
      >
        <template #fallback><ListMusic :size="36" aria-hidden="true" /></template>
      </UiAlbumCard>
    </component>
    <UiButton v-if="manage && (cursor || loadFailed)" variant="ghost" :disabled="loading" @click="load(loadFailed)">
      {{ t(loadFailed ? 'authRetry' : 'catalogMore') }}
    </UiButton>
  </div>
</template>

<style module lang="scss">
.shelf {
  min-inline-size: 0;
  padding: var(--space-md) var(--space-md) 0;
}

.form {
  display: grid;
  gap: var(--space-sm);
  max-inline-size: 30rem;
  margin-block-end: var(--space-md);
}

.create-action {
  display: flex;
  justify-content: flex-end;
  margin-block-end: var(--space-sm);
}

.actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-sm);
}
</style>
