<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { ReleaseCardTarget } from '../model/releaseDownloadInventory'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiAlbumCard } from '../../../shared/ui'
import { useReleaseDownloadStatus } from '../model/releaseDownloadInventory'

const props = defineProps<{ target: ReleaseCardTarget; subtitle?: string; artwork?: string | null; playLabel?: string }>()
defineEmits<{ open: []; play: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const status = useReleaseDownloadStatus(() => props.target)
const indicator = computed(() => {
  const value = status.value
  if (!value?.count) return undefined
  if (value.count === value.total) return { state: 'complete' as const, label: t('albumDownloadComplete') }
  return {
    state: 'partial' as const,
    label: value.total === undefined ? t('albumDownloadCount', { count: value.count }) : t('albumDownloadProgress', { count: value.count, total: value.total }),
  }
})
</script>

<template>
  <UiAlbumCard :title="target.title" :subtitle="subtitle" :artwork="artwork" :play-label="playLabel" :download-status="indicator" @open="$emit('open')" @play="$emit('play')" />
</template>
