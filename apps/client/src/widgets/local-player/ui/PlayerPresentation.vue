<script setup lang="ts">
import type { LyricsWorkspace } from '../../../features/lyrics'
import type { AppLocale, Messages } from '../../../shared/i18n'
import { ChevronLeft, Maximize, Minimize, Music2 } from '@lucide/vue'
import { computed, nextTick, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { LyricsPanel } from '../../../features/lyrics'
import { UiIconButton, UiModal, UiPlayerBar } from '../../../shared/ui'

const props = defineProps<{ title?: string | null; artwork: string | null; showLyrics: boolean; lyricsWorkspace: LyricsWorkspace }>()
const emit = defineEmits<{ seek: [positionMs: number]; artworkError: [] }>()
const expanded = defineModel<boolean>('expanded', { required: true })
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })

const showExpandedLyrics = computed(() => props.showLyrics && (props.lyricsWorkspace.loading.value || Boolean(props.lyricsWorkspace.text.value?.lines.length)))

let openerId = 'toggle-fullscreen-player'
const closePosition = ref<{ right: string; bottom: string; width: string; height: string }>()

// Read the actual normal control before Vue replaces the bar with the modal.
// Keep its right/bottom viewport offsets even when the artwork was the opener.
watch(expanded, async (open) => {
  if (open) {
    openerId = document.activeElement?.id === 'player-artwork' ? 'player-artwork' : 'toggle-fullscreen-player'
    const rect = document.getElementById('toggle-fullscreen-player')?.getBoundingClientRect()
    closePosition.value = rect?.width && rect.height ? {
      right: `${Math.max(0, document.documentElement.clientWidth - rect.right)}px`,
      bottom: `${Math.max(0, Math.min(document.documentElement.clientHeight - rect.height, document.documentElement.clientHeight - rect.bottom))}px`,
      width: `${rect.width}px`, height: `${rect.height}px`,
    } : undefined
  } else {
    await nextTick()
    if (!expanded.value && !document.querySelector('dialog[open]')) document.getElementById(openerId)?.focus({ preventScroll: true })
  }
}, { flush: 'sync' })

function close() {
  expanded.value = false
}

function backKey(event: KeyboardEvent) {
  if (!expanded.value || (event.key !== 'BrowserBack' && !(event.altKey && event.key === 'ArrowLeft'))) return
  event.preventDefault()
  close()
}

watch(() => props.title, (title) => {
  if (!title && expanded.value) void close()
})
</script>

<template>
  <component :is="expanded ? UiModal : 'div'" v-bind="expanded ? { id: 'fullscreen-player', size: 'fullscreen', flush: true, 'aria-label': t('audioPlayer') } : {}" @close="close" @keydown="backKey">
    <div :class="expanded ? [$style.stage, { [$style['with-lyrics']]: showExpandedLyrics }] : undefined">
      <template v-if="expanded">
        <img v-if="artwork" :class="$style.background" :src="artwork" alt="" aria-hidden="true" @error="emit('artworkError')">
        <div v-if="artwork" :class="$style.shade" aria-hidden="true" />
        <UiIconButton :class="$style.back" :label="t('back')" @click="close">
          <ChevronLeft :size="22" aria-hidden="true" />
        </UiIconButton>
        <UiIconButton id="close-fullscreen-player" compact :class="$style.close" :style="closePosition" :label="t('audioCloseFullscreen')" @click="close">
          <Minimize :size="18" aria-hidden="true" />
        </UiIconButton>
      </template>
      <div :class="expanded ? $style['player-column'] : undefined">
        <div v-if="expanded" :class="$style.cover" aria-hidden="true">
          <img v-if="artwork" :src="artwork" alt="" @error="emit('artworkError')">
          <Music2 v-else :size="80" />
        </div>
        <div :class="expanded ? $style.controls : undefined">
          <UiPlayerBar :expanded="expanded">
            <template #track>
              <slot name="track" />
              <slot v-if="!expanded" name="like" />
              <slot v-if="!expanded" name="menu" />
            </template>
            <template #transport>
              <slot v-if="expanded" name="like" />
              <slot name="transport" />
              <slot v-if="expanded" name="menu" />
            </template>
            <template #progress>
              <slot name="progress" />
            </template>
            <template #actions>
              <slot v-if="!expanded" name="download" />
              <slot name="actions" />
              <slot v-if="expanded" name="download" />
              <UiIconButton v-if="title && !expanded" id="toggle-fullscreen-player" compact :label="t('audioExpandPlayer')" @click="expanded = true">
                <Maximize :size="18" aria-hidden="true" />
              </UiIconButton>
            </template>
          </UiPlayerBar>
        </div>
      </div>
      <Transition :enter-active-class="$style['lyrics-transition']" :leave-active-class="$style['lyrics-transition']" :enter-from-class="$style['lyrics-hidden']" :leave-to-class="$style['lyrics-hidden']">
        <div v-if="expanded && showExpandedLyrics" :class="$style['lyrics-column']">
          <LyricsPanel :workspace="lyricsWorkspace" expanded @seek="emit('seek', $event)" />
        </div>
      </Transition>
    </div>
  </component>
</template>

<style module lang="scss" src="./PlayerPresentation.module.scss" />
