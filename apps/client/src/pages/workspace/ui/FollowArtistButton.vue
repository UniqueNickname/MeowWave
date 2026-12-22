<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { SavedAlbumState } from '../../../shared/platform'
import { Check, Plus } from '@lucide/vue'
import { onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { readFollowedArtist, setFollowedArtist } from '../../../shared/platform'
import { notify, UiButton } from '../../../shared/ui'

const props = defineProps<{ artistId: string; title: string; discovery?: boolean; libraryRevision?: number }>()
const emit = defineEmits<{ changed: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const state = ref<SavedAlbumState>()
const busy = ref(false)
let generation = 0
let operation: { active: boolean; id: string } | undefined
onScopeDispose(() => { generation++ })

async function read() {
  const request = ++generation
  try {
    const result = await readFollowedArtist(props.artistId, Boolean(props.discovery))
    if (request === generation) state.value = result
  } catch {
    if (request === generation) state.value = undefined
  }
}

async function toggle() {
  if (busy.value) return
  const request = generation
  const active = operation?.active ?? !state.value?.active
  operation ??= { active, id: crypto.randomUUID() }
  busy.value = true
  try {
    const result = await setFollowedArtist(props.artistId, Boolean(props.discovery), props.title, active, operation.id)
    if (request !== generation) return
    state.value = result
    if (result.conflict) notify.error(t('likeNeedsReview'))
    operation = undefined
    emit('changed')
  } catch {
    if (request === generation) notify.error(t('likeSaveFailed'))
  } finally {
    busy.value = false
  }
}

watch(() => props.libraryRevision, () => { if (!busy.value) void read() }, { immediate: true })
</script>

<template>
  <UiButton
    id="artist-follow" :aria-label="t(state?.active ? 'artistRemove' : 'artistSave')"
    :disabled="busy || !state" :aria-pressed="Boolean(state?.active)" :title="state?.conflict ? t('likeNeedsReview') : t(state?.active ? 'artistRemove' : 'artistSave')" @click="toggle"
  >
    <Check v-if="state?.active" :size="18" aria-hidden="true" />
    <Plus v-else :size="18" aria-hidden="true" />
    {{ t(state?.active ? 'artistFollowingLabel' : 'artistFollowLabel') }}
  </UiButton>
</template>
