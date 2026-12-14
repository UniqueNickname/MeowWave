<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { ThumbsDown } from '@lucide/vue'
import { onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { readArtistFeedback, setArtistFeedback } from '../../../shared/platform/recommendations'
import { notify, UiIconButton } from '../../../shared/ui'

const props = defineProps<{ artistId: string; discovery?: boolean; offline?: boolean }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const state = ref<{ active: boolean; cached?: boolean }>()
const busy = ref(false)
let generation = 0
onScopeDispose(() => { generation++ })

async function read() {
  const request = ++generation
  state.value = undefined
  try {
    const value = await readArtistFeedback(props.artistId)
    if (request === generation) state.value = value
  } catch {
    if (request === generation) state.value = undefined
  }
}

async function toggle() {
  if (!state.value || state.value.cached || props.offline || busy.value) return
  const request = generation
  const active = !state.value.active
  busy.value = true
  try {
    await setArtistFeedback(props.artistId, Boolean(props.discovery), active)
    if (request === generation) state.value = { active }
  } catch {
    if (request === generation) notify.error(t('likeSaveFailed'))
  } finally {
    busy.value = false
  }
}

watch(() => [props.artistId, props.discovery, props.offline], () => { void read() }, { immediate: true })
</script>

<template>
  <UiIconButton
    id="artist-dislike" :label="t(state?.active ? 'artistUndoDislike' : 'artistDislike')"
    :disabled="!state || state.cached || offline" :busy="busy" :pressed="Boolean(state?.active)" @click="toggle"
  >
    <ThumbsDown :size="20" aria-hidden="true" :fill="state?.active ? 'currentColor' : 'none'" />
  </UiIconButton>
</template>
