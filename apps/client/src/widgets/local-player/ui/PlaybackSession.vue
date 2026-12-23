<script setup lang="ts">
import type { QueueItem } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { PlaybackSessionView } from '../model/playbackSessionView'
import { onBeforeUnmount, onMounted, onUnmounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { useProvidedDownloadInventory } from '../../../features/manage-downloads'
import { usePlatformAdapter } from '../../../shared/platform'
import { isPlaybackBlocked, notify } from '../../../shared/ui'
import { createPlaybackEngine } from '../model/playbackEngine'
import { createPlaybackSessionView } from '../model/playbackSessionView'
import { useLyricsBackfill } from '../model/useLyricsBackfill'
import { usePlaybackController } from '../model/usePlaybackController'
import { useWorkspaceDownloads } from '../model/useWorkspaceDownloads'

const props = defineProps<{ profile: string; queueItems: QueueItem[]; libraryRevision: number }>()
const emit = defineEmits<{ model: [value: PlaybackSessionView | undefined]; available: [value: boolean] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const expanded = ref(false)
const inventory = useProvidedDownloadInventory()
const failed = (key: keyof Messages) => notify.error(t(key))
const controller = usePlaybackController({
  profile: () => props.profile,
  queueItems: () => props.queueItems,
  libraryRevision: () => props.libraryRevision ?? 0,
  blocked: isPlaybackBlocked,
  failed,
}, inventory, createPlaybackEngine(usePlatformAdapter()))
const downloads = useWorkspaceDownloads(inventory, controller, {
  failed,
  removed: title => notify.success(t('downloadRemoved', { title })),
  completed: title => notify.success(t('trackDownloaded', { title })),
  upgraded: title => notify.success(t('downloadUpgraded', { title })),
})
useLyricsBackfill(inventory.downloadItems, controller.lyricsWorkspace.loading, () => props.profile)
const model = createPlaybackSessionView(controller, downloads, expanded)
let disposed = false

onMounted(async () => {
  emit('model', model)
  await controller.start()
  if (disposed || !controller.supported.value) return
  emit('available', true)
})

// This renderless component is keyed to the active profile, outside layouts.
onBeforeUnmount(() => { void controller.endSession().catch(() => undefined) })
onUnmounted(() => {
  disposed = true
  emit('model', undefined)
  emit('available', false)
})
</script>

<template>
  <slot />
</template>
