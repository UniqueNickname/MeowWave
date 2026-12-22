<script setup lang="ts">
import type { CatalogTrack } from '../../../shared/platform'
import type { RecommendationCollection } from '../../../shared/platform/recommendations'
import { computed, watch } from 'vue'
import { useDailyMixArtwork } from '../model/dailyMixArtwork'
import RecommendationCollage from './RecommendationCollage.vue'

const props = defineProps<{
  id: string
  collection?: RecommendationCollection
  tracks?: CatalogTrack[]
  fetchMissing?: boolean
  compact?: boolean
  header?: boolean
  large?: boolean
}>()
const store = useDailyMixArtwork()
const images = computed(() => store.entries.get(props.id)?.images.value ?? [])
watch(() => [props.id, props.collection, props.tracks, props.fetchMissing] as const, ([id, collection, tracks, fetchMissing]) => {
  if (!collection || collection.id !== id) return
  if (tracks?.length) store.publish(collection, tracks)
  else if (fetchMissing) void store.ensure(collection)
}, { immediate: true })
</script>

<template>
  <RecommendationCollage :seed="id" :images="images" :compact="compact" :cascade="compact ? 'compact' : header ? 'header' : large ? 'large' : 'shelf'" @image-error="(index, image) => store.discardImage(id, index, image)" />
</template>
