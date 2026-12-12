<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { ArtistIdentity, CatalogDestination, DiscoveryDestination } from '../../../shared/platform'
import { UserRound } from '@lucide/vue'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { readFollowedArtists } from '../../../shared/platform'
import { UiButton, UiMediaGrid } from '../../../shared/ui'
import LibraryArtistItem from './LibraryArtistItem.vue'

const props = defineProps<{ revision: number; query: string; selectedId?: string; compact?: boolean; grid?: boolean }>()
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
  <UiMediaGrid v-if="grid && visible.length" :title="t('libraryArtists')" :count="visible.length">
    <LibraryArtistItem v-for="artist in visible" :key="artist.id" :artist="artist" grid @open="$emit('open', $event)" />
  </UiMediaGrid>
  <section v-else-if="visible.length" :aria-label="t('libraryArtists')" :aria-busy="loading">
    <h3 v-if="!compact" id="library-artists">
      <UserRound :size="17" aria-hidden="true" /> {{ t('libraryArtists') }}
    </h3>
    <ul :class="[$style.artists, { [$style.compact]: compact }]">
      <li v-for="artist in visible" :key="artist.id">
        <LibraryArtistItem :artist="artist" :active="Boolean(selectedId && (selectedId === artist.id || selectedId === artist.discovery_id))" :compact="compact" @open="$emit('open', $event)" />
      </li>
    </ul>
  </section>
  <p v-if="grid && !loading && !failed && !visible.length">{{ t('libraryNoItems') }}</p>
  <UiButton v-if="failed && !compact" variant="ghost" @click="load">
    {{ t('authRetry') }}
  </UiButton>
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
