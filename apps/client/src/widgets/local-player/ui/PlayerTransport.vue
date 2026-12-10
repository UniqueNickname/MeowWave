<script setup lang="ts">
import type { RepeatMode } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import { Pause, Play, Repeat, Repeat1, Shuffle, SkipBack, SkipForward } from '@lucide/vue'
import { useI18n } from 'vue-i18n'
import { UiIconButton } from '../../../shared/ui'

defineProps<{ playing: boolean; busy: boolean; canPlay: boolean; canPrevious: boolean; canNext: boolean; shuffle: boolean; repeat: RepeatMode }>()
defineEmits<{ togglePlay: []; previous: []; next: []; toggleShuffle: []; cycleRepeat: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
</script>

<template>
  <UiIconButton :label="t('audioShuffle')" :pressed="shuffle" :disabled="busy" @click="$emit('toggleShuffle')">
    <Shuffle :size="18" aria-hidden="true" />
  </UiIconButton>
  <UiIconButton :label="t('audioPrevious')" :disabled="busy || !canPrevious" @click="$emit('previous')">
    <SkipBack :size="20" aria-hidden="true" />
  </UiIconButton>
  <UiIconButton variant="primary" :label="t(playing ? 'audioPause' : 'audioPlay')" :disabled="busy || !canPlay" @click="$emit('togglePlay')">
    <Pause v-if="playing" :size="22" aria-hidden="true" />
    <Play v-else :size="22" aria-hidden="true" />
  </UiIconButton>
  <UiIconButton :label="t('audioNext')" :disabled="busy || !canNext" @click="$emit('next')">
    <SkipForward :size="20" aria-hidden="true" />
  </UiIconButton>
  <UiIconButton :label="t(repeat === 'off' ? 'audioRepeatOff' : repeat === 'all' ? 'audioRepeatAll' : 'audioRepeatOne')" :pressed="repeat !== 'off'" :disabled="busy" @click="$emit('cycleRepeat')">
    <Repeat1 v-if="repeat === 'one'" :size="18" aria-hidden="true" />
    <Repeat v-else :size="18" aria-hidden="true" />
  </UiIconButton>
</template>
