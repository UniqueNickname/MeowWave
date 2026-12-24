<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidPlaybackControl, AndroidPlaybackEntry, AndroidPlaybackSnapshot } from '../../../shared/platform'
import { nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { androidPlayback } from '../../../shared/platform'
import { UiButton } from '../../../shared/ui'

import AndroidMobileCover from './AndroidMobileCover.vue'

const props = defineProps<{ snapshot?: AndroidPlaybackSnapshot, busy: boolean, control: (command: AndroidPlaybackControl) => Promise<void> }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const tail = ref<AndroidPlaybackEntry[]>([])
const cursor = ref<number | null>(null)
const loading = ref(false)
const error = ref(false)
const sentinel = ref<HTMLElement>()
let observer: IntersectionObserver | undefined
watch(() => [props.snapshot?.queue_id, props.snapshot?.revision], () => {
  tail.value = []
  cursor.value = props.snapshot?.next_offset ?? null
}, { immediate: true })
async function more() {
  const offset = cursor.value
  if (offset === null || loading.value) return
  loading.value = true
  error.value = false
  try {
    const page = await androidPlayback.snapshot(offset, 30)
    if (page.queue_id !== props.snapshot?.queue_id || page.revision !== props.snapshot?.revision) return
    const known = new Set([...props.snapshot.items, ...tail.value].map(item => item.id))
    tail.value.push(...page.items.filter(item => !known.has(item.id)))
    cursor.value = offset === page.next_offset ? null : page.next_offset
  } catch { error.value = true }
  finally {
    loading.value = false
    if (!error.value && cursor.value !== null) void nextTick(() => {
      const box = sentinel.value?.getBoundingClientRect()
      if (box && box.top < window.innerHeight+120 && box.bottom>=0) void more()
    })
  }
}
onMounted(() => { observer = new IntersectionObserver(records => { if (records.some(row => row.isIntersecting)) void more() }, {rootMargin:'120px'}); if (sentinel.value) observer.observe(sentinel.value) })
watch(sentinel, (current,previous) => { if (previous) observer?.unobserve(previous); if (current) observer?.observe(current) })
onUnmounted(() => observer?.disconnect())
</script>

<template>
  <section :class="$style.queue">
    <h2>{{ t('androidPlayer.queueCount', { count: snapshot?.size ?? 0 }) }}</h2>
    <button v-for="row in [...(snapshot?.items ?? []), ...tail]" :key="row.id" type="button" :class="[$style.row,{[$style.current]:row.id === snapshot?.current?.id}]" :disabled="busy" @click="control({action:'select',entry_id:row.id})">
      <span :class="$style.icon"><AndroidMobileCover :id="row.recording_id" kind="recording" /></span><span :class="$style.text"><strong>{{ row.title }}</strong><span>{{ row.artist }}</span></span>
    </button>
    <p v-if="error" role="alert">
      {{ t('androidMobile.error') }}
    </p>
    <UiButton v-if="error && cursor !== null" :disabled="loading" @click="more">
      {{ t('androidDownloads.more') }}
    </UiButton>
    <div v-else-if="cursor !== null" ref="sentinel" :class="$style.sentinel" aria-hidden="true" />
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.sentinel {
  block-size: 1px;
}

.queue {
  display: grid;
  gap: var(--space-xs);
}

.queue h2 {
  margin: 0 0 8px;

  @include type.text-heading(section);
}

.row {
  display: flex;
  align-items: center;
  gap: 0;
  min-block-size: 62px;
  padding: 6px;
  border: 0;
  border-radius: 12px;
  background: transparent;
  color: inherit;

  @include type.text-inherit; @include type.text-align-start;
}

.current {
  background: var(--color-selected);
  color: var(--color-accent);
}

.icon {
  display: grid;
  place-items: center;
  flex: none;
  inline-size: 48px;
  block-size: 48px;
  border-radius: 10px;
  background: var(--color-field);
}

.text {
  display: grid;
  min-inline-size: 0;
}

.text strong, .text span {
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.text span {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.row > * + * {
  margin-inline-start: 12px;
}
</style>
