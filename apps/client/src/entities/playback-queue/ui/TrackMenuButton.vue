<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { TrackMenuTarget } from '../model/trackMenu'
import { Ellipsis } from '@lucide/vue'
import { useI18n } from 'vue-i18n'
import { UiIconButton } from '../../../shared/ui'
import { useTrackMenu } from '../model/trackMenu'

defineProps<{ target: TrackMenuTarget }>()
const open = useTrackMenu()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
</script>

<template>
  <UiIconButton v-if="open" compact :label="t('trackActions', { title: target.title })" aria-haspopup="dialog" @click="open(target, 'actions')">
    <Ellipsis :size="20" aria-hidden="true" />
  </UiIconButton>
</template>
