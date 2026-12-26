<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidPlaybackControl, AndroidPlaybackEntry, AndroidPlaybackSnapshot, AndroidPlaybackSource, AndroidTrack } from '../../../shared/platform'
import { Ellipsis, Heart } from '@lucide/vue'
import { nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { androidAccount, androidPlayback } from '../../../shared/platform'
import { UiButton, UiIconButton } from '../../../shared/ui'

import { mobilePlaybackTrack } from '../model/mobilePlaybackTrack'
import AndroidListeningPage from './AndroidListeningPage.vue'
import AndroidMobileCover from './AndroidMobileCover.vue'

const props = defineProps<{ snapshot?: AndroidPlaybackSnapshot, busy: boolean, offline?: boolean, control: (command: AndroidPlaybackControl) => Promise<void>, queue: (source: AndroidPlaybackSource, shuffle?: boolean, start?: string) => Promise<void> }>()
const emit = defineEmits<{ actions: [track: AndroidTrack] }>()
const tab = ref<'queue' | 'history'>('queue')
const liked = ref(false)
const opening = ref<string | null>(null)
let alive = true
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
watch(() => props.snapshot?.current?.recording_id, async (id, _, invalidate) => {
  let active = true
  invalidate(() => { active = false })
  liked.value = false
  if (!id) return
  try { const state = await androidAccount.likeState(id); if (active) liked.value = state.active }
  catch { /* A missing like snapshot is not a like. */ }
}, { immediate: true })
async function actions(row: AndroidPlaybackEntry) {
  if (opening.value !== null) return
  opening.value = row.id
  const queueId = props.snapshot?.queue_id
  const revision = props.snapshot?.revision
  try {
    const track = await mobilePlaybackTrack(row)
    if (alive && queueId === props.snapshot?.queue_id && revision === props.snapshot?.revision && tab.value === 'queue') emit('actions', track)
  } finally { opening.value = null }
}
onUnmounted(() => { alive = false; observer?.disconnect() })
</script>

<template>
  <section :class="$style.queue" :aria-label="t('androidPlayer.queueCount', { count: snapshot?.size ?? 0 })">
    <div :class="$style.tabs" role="group" :aria-label="t('androidMobile.queue')">
      <button type="button" :aria-pressed="tab === 'queue'" @click="tab = 'queue'">
        {{ t('androidMobile.queue') }}
      </button>
      <button type="button" :aria-pressed="tab === 'history'" @click="tab = 'history'">
        {{ t('androidPersonal.queueHistory') }}
      </button>
    </div>
    <AndroidListeningPage v-if="tab === 'history'" :class="$style.history" mode="history" :busy="busy" :offline="offline" :queue="queue" />
    <div v-else :class="$style.rows" :aria-busy="loading">
      <p v-if="!snapshot?.items.length && !tail.length && !loading" :class="$style.empty">
        {{ t('androidPlayer.empty') }}
      </p>
      <article v-for="row in [...(snapshot?.items ?? []), ...tail]" :key="row.id" :class="[$style.row,{[$style.current]:row.id === snapshot?.current?.id}]">
        <button type="button" :class="$style.track" :disabled="busy" :aria-current="row.id === snapshot?.current?.id ? 'true' : undefined" @click="control({action:'select',entry_id:row.id})">
          <span :class="$style.icon"><AndroidMobileCover :id="row.recording_id" kind="recording" /></span>
          <span :class="$style.text"><strong>{{ row.title }}</strong><span>{{ row.artist }}</span></span>
        </button>
        <span v-if="row.id === snapshot?.current?.id && liked" :class="$style.liked" :title="t('androidMobile.liked')"><Heart :size="20" fill="currentColor" aria-hidden="true" /></span>
        <UiIconButton :label="t('androidMobile.moreActions')" :busy="opening === row.id" @click="actions(row)">
          <Ellipsis :size="20" />
        </UiIconButton>
      </article>
      <p v-if="error" role="alert" :class="$style.empty">
        {{ t('androidMobile.error') }}
      </p>
      <UiButton v-if="error && cursor !== null" :disabled="loading" @click="more">
        {{ t('androidDownloads.more') }}
      </UiButton>
      <div v-else-if="cursor !== null" ref="sentinel" :class="$style.sentinel" aria-hidden="true" />
    </div>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.sentinel {
  block-size: 1px;
}

.queue {
  display: flex;
  flex-direction: column;
  min-block-size: 100%;
  padding: 12px 5px 14px;
  border: 1px solid var(--glass-border);
  border-radius: 28px;
  background: var(--ag-mobile-panel-fill, var(--fill-panel));
}

.tabs {
  display: flex;
  align-items: center;
  margin: 0 6px 12px;
  padding: 4px;
  min-block-size: 52px;
  border: 1px solid var(--glass-border);
  border-radius: var(--radius-pill);
  background: var(--ag-mobile-player-fill, var(--fill-panel));
}

.tabs button {
  flex: 1 1 0;
  min-inline-size: 0;
  min-block-size: 44px;
  padding: 4px;
  border: 0;
  border-radius: var(--radius-pill);
  background: transparent;
  color: var(--color-text-primary);

  @include type.text-style(action);
  @include type.text-weight(bold);
}

.tabs button[aria-pressed='true'] {
  background: var(--fill-accent);
  color: var(--color-on-accent);
}

.queue .history {
  border: 0;
  border-radius: 0;
  padding: 0 6px;
  background: transparent;
}

.rows {
  display: grid;
  align-content: start;
}

.row {
  display: flex;
  align-items: center;
  gap: 0;
  min-block-size: 58px;
  padding-inline: 5px 0;
  border: 1px solid transparent;
  border-radius: 14px;
}

.current {
  background: var(--ag-mobile-row-active, var(--color-selected));
  border-color: var(--ag-mobile-row-border, var(--glass-border));
  color: var(--color-accent);
}

.track {
  display: flex;
  align-items: center;
  gap: 0;
  flex: 1;
  min-inline-size: 0;
  min-block-size: 56px;
  padding: 0;
  border: 0;
  background: transparent;
  color: inherit;

  @include type.text-inherit;
  @include type.text-align-start;
}

.icon {
  display: block;
  flex: none;
  inline-size: 44px;
  block-size: 44px;
  border-radius: 10px;
  overflow: hidden;
  background: var(--color-field);
}

.icon > span {
  border-radius: inherit;
}

.text {
  display: grid;
  min-inline-size: 0;
  gap: 0;
  margin-inline-start: 12px;
}

.text strong, .text span {
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.text strong {
  @include type.text-style(body);
  @include type.text-weight(bold);
}

.text span {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.liked {
  display: grid;
  place-items: center;
  flex: 0 0 48px;
  color: var(--color-accent);
}

.row > button:last-child {
  min-inline-size: 48px;
  min-block-size: 48px;
}

.empty {
  color: var(--color-text-secondary);
  padding-inline: 8px;
  overflow-wrap: anywhere;
}
</style>
