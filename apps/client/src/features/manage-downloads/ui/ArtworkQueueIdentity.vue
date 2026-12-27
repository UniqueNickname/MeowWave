<script setup lang="ts">
import type { BackgroundArtworkLabel } from '../../../shared/platform/ambient-background'
import { Image } from '@lucide/vue'
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { queueRowArtwork, useRowVisibility } from '../../../entities/catalog-entry'
import { readBackgroundQueuePreview } from '../../../shared/platform/ambient-background'
import { readCatalogArtwork } from '../../../shared/platform/catalog'

const props = defineProps<{
  digest?: string
  labels?: BackgroundArtworkLabel[]
  count?: number
  preview?: string | null
  ready?: boolean
  recordingId?: string
  title?: string
  album?: string | null
  artist?: string | null
}>()
const { t } = useI18n()
const row = ref<HTMLElement | null>(null)
const shown = useRowVisibility(row)
const local = ref<string | null>(null)
const failed = ref<string>()
const remote = ref<string | null>(null)
const artwork = computed(() => props.preview || local.value || remote.value)
const first = computed(() => props.labels?.[0])
const title = computed(() => first.value?.title ?? props.title ?? t('artworkQueueUnknown'))
const subtitle = computed(() => [first.value?.artist ?? props.artist, first.value?.album ?? props.album].filter(Boolean).join(' · '))
const related = computed(() => {
  const titles = [...new Set((props.labels ?? []).slice(1).map(label => label.title).filter(name => name !== title.value))]
  return titles.slice(0, 3).join(' · ')
})
const details = computed(() => [title.value, subtitle.value, ...(props.labels ?? []).slice(1).map(label => [label.title, label.artist, label.album].filter(Boolean).join(' · ')), props.digest].filter(Boolean).join('\n'))
const shortDigest = computed(() => props.digest ? `${props.digest.slice(0, 8)}…${props.digest.slice(-8)}` : '')
watch([() => props.recordingId, shown], async ([id, visible], _, onCleanup) => {
  if (!id || !visible) return
  let active = true
  onCleanup(() => { active = false })
  const image = await queueRowArtwork(() => readCatalogArtwork('recording', id, false, true), () => active)
  if (active) local.value = image
}, { immediate: true })
watch([() => props.digest, () => props.ready, () => props.preview, shown], async ([digest, ready, preview, visible], _, onCleanup) => {
  if (!digest || !ready || preview || !visible || remote.value) return
  let active = true
  onCleanup(() => { active = false })
  const image = await queueRowArtwork(() => readBackgroundQueuePreview(digest), () => active)
  if (active) remote.value = image
}, { immediate: true })
</script>

<template>
  <div ref="row" :class="$style.identity" :title="details">
    <div :class="$style.cover">
      <img v-if="artwork && failed !== artwork" :src="artwork" alt="" loading="lazy" @error="failed = artwork">
      <Image v-else :size="21" aria-hidden="true" />
    </div>
    <div :class="$style.details">
      <strong :class="$style.title">{{ title }}</strong>
      <span v-if="subtitle" :class="$style.metadata">{{ subtitle }}</span>
      <span v-if="related" :class="$style.metadata">{{ related }}</span>
      <span v-if="(count ?? 0) > 1" :class="$style.metadata">{{ t('artworkQueueLinked', { count }) }}</span>
      <span v-if="!first && !props.title && shortDigest" :class="$style.metadata">{{ shortDigest }}</span>
    </div>
  </div>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.identity {
  display: flex;
  align-items: center;
  min-inline-size: 0;
  gap: 0.875rem;
}

.cover {
  display: grid;
  flex: none;
  place-items: center;
  inline-size: 3.125rem;
  aspect-ratio: 1;
  overflow: hidden;
  border-radius: 0.625rem;
  background: var(--ag-control-fill, var(--color-field));
  color: var(--color-iris);
}

.cover img {
  inline-size: 100%;
  block-size: 100%;
  object-fit: cover;
}

.details {
  min-inline-size: 0;
  display: grid;
  gap: 0.0625rem;
}

.title {
  overflow-wrap: anywhere;

  @include type.text-style(track-title);
  @include type.text-weight(extra-bold);
}

.metadata {
  color: var(--color-text-secondary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;

  @include type.text-style(body);
}
</style>
