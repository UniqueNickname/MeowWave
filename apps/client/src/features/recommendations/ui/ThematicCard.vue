<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { ThematicCollection } from '../model/thematicCollections'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiAlbumCard } from '../../../shared/ui'
import { acousticPresentation } from '../model/acousticPresentation'
import { thematicArtwork } from '../model/thematicArtwork'
import { collectionArtworkKey, specializedTitleKey, thematicTitleKey } from '../model/thematicCollections'
import { recommendationTracks } from '../model/tracks'

const props = defineProps<{ theme: ThematicCollection; playable?: boolean }>()
defineEmits<{ open: []; play: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const count = computed(() => recommendationTracks(props.theme.items).length)
const artwork = computed(() => thematicArtwork(collectionArtworkKey(props.theme.collection)))
const acoustic = computed(() => props.theme.collection.kind === 'acoustic'
  ? acousticPresentation(t, props.theme.collection, props.theme.items) : undefined)
const title = computed(() => acoustic.value?.title
  ?? t(specializedTitleKey(props.theme.collection.kind) ?? thematicTitleKey(props.theme.collection)))
const subtitle = computed(() => acoustic.value
  ? acoustic.value.artistPreview || t('recommendationTrackCount', { count: count.value })
  : `MeowWave · ${t('recommendationTrackCount', { count: count.value })}`)
</script>

<template>
  <UiAlbumCard
    :title="title"
    :subtitle="subtitle" :multiline-subtitle="Boolean(acoustic?.artistPreview)"
    :artwork="artwork" :play-label="playable ? t('collectionPlay') : undefined"
    @open="$emit('open')" @play="$emit('play')"
  />
</template>
