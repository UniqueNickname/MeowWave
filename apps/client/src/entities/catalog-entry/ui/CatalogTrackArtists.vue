<script setup lang="ts">
import type { CatalogDestination, CatalogTrack, DiscoveryDestination } from '../../../shared/platform'
import { artistDestination } from '../model/destinations'

defineProps<{ recording: CatalogTrack; navigable?: boolean; fallback?: string | null }>()
defineEmits<{ open: [destination: CatalogDestination | DiscoveryDestination] }>()
</script>

<template>
  <button v-if="!recording.artists.length && navigable && recording.metadata?.discovery_artist_id && recording.metadata.artist_label" type="button" :class="$style.link" @click="$emit('open', { kind: 'discovery', scope: 'artist', id: recording.metadata.discovery_artist_id, title: recording.metadata.artist_label })">
    {{ recording.metadata.artist_label }}
  </button>
  <span v-else-if="!recording.artists.length">{{ recording.metadata?.artist_label ?? fallback }}</span>
  <span v-else-if="navigable" :class="$style.artists">
    <button v-for="artist in recording.artists" :key="artist.id" type="button" @click="$emit('open', artistDestination(artist))">{{ artist.name }}</button>
  </span>
  <span v-else>{{ recording.artists.map(artist => artist.name).join(', ') }}</span>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.artists {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs);
}

.link, .artists button {
  border: 0;
  padding: 0;
  background: transparent;
  color: inherit;

  @include type.text-inherit;
  @include type.text-underline;

  cursor: pointer;
}

.link:hover, .artists button:hover {
  color: var(--color-accent);
}
</style>
