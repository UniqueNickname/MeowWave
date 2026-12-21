<script setup lang="ts">
import type { LyricsWord } from '../model/types'
import type { LyricsWorkspace } from '../model/useLyricsWorkspace'
import { computed } from 'vue'

const props = defineProps<{ text: string; words?: LyricsWord[]; workspace: LyricsWorkspace; index: number }>()
const active = computed(() => props.workspace.activeLineIndex.value === props.index ? props.workspace.activeWord.value : -1)
const parts = computed(() => {
  let cursor = 0
  const resolved = (props.words ?? []).map((word) => {
    const prefix = props.text.slice(cursor, word.from)
    cursor = word.to
    return { prefix, label: props.text.slice(word.from, word.to), reading: word.reading, start: word.start_ms }
  })
  return { resolved, tail: props.text.slice(cursor) }
})
</script>

<template>
  <template v-for="(part, wordIndex) in parts.resolved" :key="wordIndex">
    {{ part.prefix }}<span :class="{ [$style.active]: active === wordIndex }" :data-lyric-start="part.start" :data-lyric-word="active === wordIndex ? 'active' : 'inactive'"><ruby v-if="part.reading">{{ part.label }}<rt>{{ part.reading }}</rt></ruby><template v-else>{{ part.label }}</template></span>
  </template>{{ parts.tail }}
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.active {
  @include type.text-underline;

  text-underline-offset: 0.19em;
}
</style>
