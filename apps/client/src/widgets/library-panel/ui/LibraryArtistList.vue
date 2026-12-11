<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { ArtistIdentity, CatalogDestination, DiscoveryDestination } from '../../../shared/platform'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { readFollowedArtists } from '../../../shared/platform'
import { UiButton, UiSkeleton } from '../../../shared/ui'
import LibraryArtistItem from './LibraryArtistItem.vue'

const props = defineProps<{ revision: number; query: string; selectedId?: string; compact?: boolean }>()
defineEmits<{ open: [destination: CatalogDestination | DiscoveryDestination] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const items = ref<ArtistIdentity[]>([])
const loading = ref(false)
const failed = ref(false)
let generation = 0
onScopeDispose(() => { generation++ })
const visible = computed(() => {
  const query = props.compact ? '' : props.query.trim().toLocaleLowerCase()
  return items.value.filter(artist => !query || artist.name.toLocaleLowerCase().includes(query))
})

async function load() {
  const request = ++generation
  loading.value = true
  failed.value = false
  try {
    const result = await readFollowedArtists()
    if (request === generation) items.value = result
  } catch {
    if (request === generation) failed.value = true
  } finally {
    if (request === generation) loading.value = false
  }
}

watch(() => props.revision, () => { void load() }, { immediate: true })
</script>

<template>
  <div :aria-busy="loading">
    <ul v-if="visible.length" :class="[$style.artists, { [$style.compact]: compact }]">
      <li v-for="artist in visible" :key="artist.id">
        <LibraryArtistItem :artist="artist" :active="Boolean(selectedId && (selectedId === artist.id || selectedId === artist.discovery_id))" :compact="compact" @open="$emit('open', $event)" />
      </li>
    </ul>
    <template v-if="!compact">
      <UiSkeleton v-if="loading && !items.length" />
      <UiButton v-else-if="failed" variant="ghost" @click="load">
        {{ t('authRetry') }}
      </UiButton>
      <p v-else-if="!visible.length">
        {{ t(query.trim() && items.length ? 'libraryNoMatchingArtists' : 'libraryNoArtists') }}
      </p>
    </template>
  </div>
</template>

<style module lang="scss">
.artists {
  margin: 0;
  padding: 0;
  list-style: none;
}

.compact {
  display: grid;
  justify-items: center;
  gap: var(--space-xs);
}
</style>
