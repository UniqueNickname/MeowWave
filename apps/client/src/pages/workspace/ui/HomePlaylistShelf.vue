<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { Playlist } from '../../../shared/platform'
import { Heart, ListMusic } from '@lucide/vue'
import { useI18n } from 'vue-i18n'
import { UiAlbumCard, UiMediaSlider } from '../../../shared/ui'

defineProps<{ playlists: Playlist[] }>()
defineEmits<{ openPlaylist: [playlist: Playlist]; openLikedTracks: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
</script>

<template>
  <div :class="$style.shelf">
    <UiMediaSlider :title="t('libraryPlaylists')" :previous-label="t('carouselPrevious')" :next-label="t('carouselNext')">
      <UiAlbumCard :title="t('libraryLikedTracks')" @open="$emit('openLikedTracks')">
        <template #fallback><Heart :size="36" aria-hidden="true" /></template>
      </UiAlbumCard>
      <UiAlbumCard
        v-for="playlist in playlists" :key="playlist.id" :title="playlist.title"
        :subtitle="playlist.creation_status ? t(playlist.creation_status === 'pending' ? 'playlistCreationPending' : 'playlistCreationConflict') : t('playlistItemCount', { count: playlist.item_count })"
        @open="$emit('openPlaylist', playlist)"
      >
        <template #fallback><ListMusic :size="36" aria-hidden="true" /></template>
      </UiAlbumCard>
    </UiMediaSlider>
  </div>
</template>

<style module lang="scss">
.shelf {
  min-inline-size: 0;
  padding: var(--space-md) var(--space-md) 0;
}
</style>
