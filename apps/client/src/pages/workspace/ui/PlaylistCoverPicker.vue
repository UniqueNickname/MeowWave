<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogTrack, PlaylistItem } from '../../../shared/platform'
import { ListMusic } from '@lucide/vue'
import { onScopeDispose, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { readCatalogArtwork } from '../../../shared/platform/catalog'
import { readDiscoveryArtwork } from '../../../shared/platform/discovery'
import { UiAlbumCard, UiButton, UiSkeleton } from '../../../shared/ui'

const props = defineProps<{ loadAll: () => Promise<PlaylistItem[]> }>()
defineEmits<{ select: [cover: string]; cancel: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const tracks = ref<{ id: string; recording: CatalogTrack }[]>([])
const covers = ref<{ id: string; title: string; artwork: string }[]>([])
const position = ref(0)
const loading = ref(false)
const failed = ref(false)
let disposed = false
onScopeDispose(() => { disposed = true })

async function more() {
  if (loading.value || disposed) return
  loading.value = true
  failed.value = false
  try {
    if (!position.value) {
      const items = await props.loadAll()
      if (disposed) return
      const seen = new Set<string>()
      tracks.value = items.flatMap(({ recording, recording_id }) => {
        if (!recording) return []
        const key = recording.metadata?.release_id ?? recording.id
        if (seen.has(key)) return []
        seen.add(key)
        return [{ id: recording_id, recording }]
      })
    }
    const batch = tracks.value.slice(position.value, position.value + 12)
    const images = await Promise.all(batch.map(async ({ id, recording: track }) => {
      const local = await readCatalogArtwork('recording', track.id).catch(() => null)
      const url = track.metadata?.artwork_url
      const artwork = local ?? (url ? await readDiscoveryArtwork(url).catch(() => null) : null)
      return artwork ? { id, title: track.metadata?.album_title ?? track.title, artwork } : undefined
    }))
    if (disposed) return
    const seen = new Set(covers.value.map(item => item.artwork))
    for (const image of images) {
      if (!image || seen.has(image.artwork)) continue
      seen.add(image.artwork)
      covers.value.push(image)
    }
    position.value += batch.length
  } catch {
    if (!disposed) failed.value = true
  } finally {
    if (!disposed) loading.value = false
  }
}
void more()
</script>

<template>
  <div :aria-busy="loading">
    <h2 :class="$style.heading">
      {{ t('playlistCoverChoose') }}
    </h2>
    <div :class="$style.grid">
      <UiAlbumCard :title="t('playlistCoverDefault')" @open="$emit('select', 'auto')">
        <template #fallback>
          <ListMusic :size="30" aria-hidden="true" />
        </template>
      </UiAlbumCard>
      <UiAlbumCard v-for="cover in covers" :key="cover.id" :title="cover.title" :artwork="cover.artwork" @open="$emit('select', cover.id)" />
      <UiSkeleton v-if="loading" shape="square" />
    </div>
    <p v-if="!loading && !failed && !covers.length && position >= tracks.length" :class="$style.feedback">
      {{ t('playlistCoverEmpty') }}
    </p>
    <div :class="$style.actions">
      <UiButton v-if="failed || position < tracks.length" variant="ghost" :disabled="loading" @click="more">
        {{ t(failed ? 'authRetry' : 'catalogMore') }}
      </UiButton>
      <UiButton variant="ghost" @click="$emit('cancel')">
        {{ t('playlistCancel') }}
      </UiButton>
    </div>
  </div>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.heading {
  margin: 0 0 var(--space-md);

  @include type.text-style(section);
}

.grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(6rem, 1fr));
  gap: var(--space-xs);
  max-block-size: min(45vh, 24rem);
  overflow-y: auto;
}

.actions {
  display: flex;
  justify-content: flex-end;
  gap: var(--space-xs);
  margin-block-start: var(--space-md);
}

.feedback {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}
</style>
