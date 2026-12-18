<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { ThematicCollection } from '../model/thematicCollections'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiAlbumCard } from '../../../shared/ui'
import { thematicArtwork } from '../model/thematicArtwork'
import { acousticMixNumber, collectionArtworkKey, specializedTitleKey, thematicTitleKey } from '../model/thematicCollections'
import { recommendationTracks } from '../model/tracks'

const props = defineProps<{ theme: ThematicCollection; playable?: boolean }>()
defineEmits<{ open: []; play: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const count = computed(() => recommendationTracks(props.theme.items).length)
const artwork = computed(() => thematicArtwork(collectionArtworkKey(props.theme.collection)))
const title = computed(() => {
  const collection = props.theme.collection
  if (collection.kind !== 'acoustic') return t(specializedTitleKey(collection.kind) ?? thematicTitleKey(collection))
  const number = acousticMixNumber(collection)
  return number === undefined ? t('recommendationAcoustic') : t('recommendationAcousticMix', { number })
})
</script>

<template>
  <UiAlbumCard
    :title="title"
    :subtitle="`MeowWave · ${t('recommendationTrackCount', { count })}`"
    :artwork="artwork" :play-label="playable ? t('collectionPlay') : undefined"
    @open="$emit('open')" @play="$emit('play')"
  />
</template>
