<script setup lang="ts">
import type { LyricsWorkspace } from '../../../features/lyrics'
import type { AppLocale, Messages } from '../../../shared/i18n'
import { Maximize, Minimize, Music2 } from '@lucide/vue'
import { computed, nextTick, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { LyricsPanel } from '../../../features/lyrics'
import { UiIconButton, UiModal, UiPlayerBar } from '../../../shared/ui'

const props = defineProps<{ title?: string | null; artwork: string | null; showLyrics: boolean; lyricsWorkspace: LyricsWorkspace }>()
const emit = defineEmits<{ seek: [positionMs: number]; artworkError: [] }>()
const expanded = defineModel<boolean>('expanded', { required: true })
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })

const showExpandedLyrics = computed(() => props.showLyrics && (props.lyricsWorkspace.loading.value || Boolean(props.lyricsWorkspace.text.value?.lines.length)))

let openerId = 'toggle-fullscreen-player'

watch(expanded, (open) => {
  if (open) openerId = document.activeElement?.id === 'player-artwork' ? 'player-artwork' : 'toggle-fullscreen-player'
}, { flush: 'sync' })

async function close() {
  expanded.value = false
  await nextTick()
  document.getElementById(openerId)?.focus()
}

watch(() => props.title, (title) => {
  if (!title && expanded.value) void close()
})
</script>

<template>
  <component :is="expanded ? UiModal : 'div'" v-bind="expanded ? { id: 'fullscreen-player', size: 'fullscreen', flush: true, 'aria-label': t('audioPlayer') } : {}" @close="close">
    <div :class="expanded ? [$style.stage, { [$style['with-lyrics']]: showExpandedLyrics }] : undefined">
      <template v-if="expanded">
        <img v-if="artwork" :class="$style.background" :src="artwork" alt="" aria-hidden="true" @error="emit('artworkError')">
        <div v-if="artwork" :class="$style.shade" aria-hidden="true" />
        <UiIconButton id="close-fullscreen-player" :class="$style.close" :label="t('audioCloseFullscreen')" @click="close">
          <Minimize :size="22" aria-hidden="true" />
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
