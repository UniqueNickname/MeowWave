<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { SavedAlbumState } from '../../../shared/platform'
import { Heart } from '@lucide/vue'
import { onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { readDiscoveryAlbum, readSavedAlbum, setDiscoveryAlbum, setSavedAlbum } from '../../../shared/platform'
import { notify, UiIconButton } from '../../../shared/ui'

const props = defineProps<{ groupId: string; discovery?: boolean; libraryRevision?: number }>()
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
    const result = await (props.discovery ? readDiscoveryAlbum(props.groupId) : readSavedAlbum(props.groupId))
    if (request === generation) state.value = result
  } catch {
    if (request === generation) state.value = undefined
  }
}

async function toggle() {
  if (busy.value) return
  busy.value = true
  let request = generation
  try {
    if (!state.value) {
      await read()
      request = generation
      if (!state.value) {
        notify.error(t('likeSaveFailed'))
        return
      }
    }
    const active = operation?.active ?? !state.value.active
    operation ??= { active, id: crypto.randomUUID() }
    const result = await (props.discovery ? setDiscoveryAlbum(props.groupId, active, operation.id) : setSavedAlbum(props.groupId, active, operation.id))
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
  <UiIconButton id="album-like" :label="t(state?.active ? 'albumRemove' : 'albumSave')" :disabled="busy" :pressed="Boolean(state?.active)" :title="state?.conflict ? t('likeNeedsReview') : t(state?.active ? 'albumRemove' : 'albumSave')" @click="toggle">
    <Heart :size="20" aria-hidden="true" :fill="state?.active ? 'currentColor' : 'none'" />
  </UiIconButton>
</template>
