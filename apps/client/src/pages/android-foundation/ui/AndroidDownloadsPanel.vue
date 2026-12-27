<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidDownloadControl, AndroidDownloadSnapshot, AndroidMediaWorkKind, AndroidPlaybackSource, AndroidUpgrade } from '../../../shared/platform'
import { Download, Play, RotateCw, Shuffle, Trash2, X } from '@lucide/vue'
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiIconButton } from '../../../shared/ui'
import { downloadError } from '../model/useAndroidDownloads'
import AndroidDownloadSettings from './AndroidDownloadSettings.vue'
import AndroidMediaWorkPanel from './AndroidMediaWorkPanel.vue'
import AndroidMobileCover from './AndroidMobileCover.vue'
import AndroidSourceRequest from './AndroidSourceRequest.vue'

const props = defineProps<{
  snapshot?: AndroidDownloadSnapshot
  error: string
  busy: boolean
  moreBusy: boolean
  readyOnly?: boolean
  command: (action: AndroidDownloadControl) => Promise<void>
  more: () => Promise<void>
  refresh: () => Promise<void>
  queue: (source: AndroidPlaybackSource, shuffle?: boolean, start?: string) => Promise<void>
}>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
type Tab = 'audio' | AndroidMediaWorkKind
const tabs: Tab[] = ['audio', 'lyrics', 'embeddings', 'artwork']
const selected = ref<Tab>('audio')
const mediaWork = ref<InstanceType<typeof AndroidMediaWorkPanel>>()
const tablist = ref<HTMLElement>()
watch(() => props.readyOnly, () => { selected.value = 'audio' })
function changeTab(event: KeyboardEvent) {
  const offset = event.key === 'ArrowRight' ? 1 : event.key === 'ArrowLeft' ? -1 : 0
  if (!offset && event.key !== 'Home' && event.key !== 'End') return
  event.preventDefault()
  const index = event.key === 'Home' ? 0 : event.key === 'End' ? tabs.length - 1
    : (tabs.indexOf(selected.value) + offset + tabs.length) % tabs.length
  selected.value = tabs[index] ?? 'audio'
  tablist.value?.querySelectorAll<HTMLButtonElement>('[role="tab"]')[index]?.focus()
}
async function refresh() {
  if (selected.value === 'audio' || props.readyOnly) await props.refresh()
  else await mediaWork.value?.refresh()
}
defineExpose({ refresh })
const metered = ref(false)
const playError = ref('')
const deleteId = ref<string>()
const queueing = ref(false)
const rows = computed(() => props.readyOnly ? props.snapshot?.items.filter(row => row.state === 'ready') ?? [] : props.snapshot?.items ?? [])
const sentinel = ref<HTMLElement>()
let observer: IntersectionObserver | undefined
const number = computed(() => new Intl.NumberFormat(undefined, { maximumFractionDigits: 1 }))
const format = (mime: string | null) => ({ 'audio/flac': 'FLAC', 'audio/mp4': 'M4A', 'audio/mpeg': 'MP3', 'audio/aac': 'AAC', 'audio/wav': 'WAV', 'audio/ogg': 'OGG' })[mime ?? ''] ?? ''
const size = (value: number) => value >= 1024 ** 3 ? `${number.value.format(value / 1024 ** 3)} GiB` : `${number.value.format(value / 1024 ** 2)} MiB`
const upgrading = (state?: AndroidUpgrade['state']) => !!state && ['queued', 'downloading', 'waiting_storage', 'waiting_wifi', 'retry'].includes(state)
const canCancelAll = computed(() => (props.snapshot?.pending_count ?? rows.value.filter(row => upgrading(row.upgrade?.state) || ['queued', 'downloading', 'waiting_storage', 'waiting_wifi', 'retry', 'failed', 'paused'].includes(row.state)).length) > 0)
onMounted(() => {
  observer = new IntersectionObserver(records => { if (records.some(row => row.isIntersecting)) void props.more() }, {rootMargin:'120px'})
  if (sentinel.value) observer.observe(sentinel.value)
})
watch(sentinel, (current,previous) => { if (previous) observer?.unobserve(previous); if (current) observer?.observe(current) })
watch(() => props.moreBusy, loading => {
  const box=sentinel.value?.getBoundingClientRect()
  if (!loading && !props.error && box && box.top < window.innerHeight+120 && box.bottom>=0 && props.snapshot?.next_offset!=null) void props.more()
})
onUnmounted(() => observer?.disconnect())
async function play(shuffle: boolean) {
  queueing.value = true
  playError.value = ''
  try { await props.queue({ source: 'downloaded' }, shuffle) }
  catch (reason) { playError.value = downloadError(reason) }
  finally { queueing.value = false }
}
</script>

<template>
  <section :class="$style.panel" :aria-busy="selected === 'audio' && busy">
    <div v-if="!readyOnly" ref="tablist" :class="$style.tabs" role="tablist" :aria-label="t('androidDownloads.title')" @keydown="changeTab">
      <button
        v-for="tab in tabs" :id="`android-download-tab-${tab}`" :key="tab" type="button" role="tab"
        :aria-selected="selected === tab" :aria-controls="selected === tab ? 'android-download-tab-panel' : undefined"
        :aria-label="t(`downloadsTab_${tab}`)" :tabindex="selected === tab ? 0 : -1" @click="selected = tab"
      >
        {{ t(tab === 'lyrics' ? 'androidDownloads.workLyricsTab' : `downloadsTab_${tab}`) }}
      </button>
    </div>
    <div v-if="selected === 'audio' || readyOnly" id="android-download-tab-panel" :class="$style.content" :role="readyOnly ? undefined : 'tabpanel'" :aria-labelledby="readyOnly ? undefined : 'android-download-tab-audio'">
      <div v-if="snapshot" :class="$style.summary">
        <span>{{ t('androidDownloads.saved') }}</span>
        <strong>{{ t('androidDownloads.summary', { count: number.format(snapshot.ready_count), size: size(snapshot.saved_bytes) }) }}</strong>
        <progress :value="snapshot.saved_bytes" :max="snapshot.settings.quota_bytes" :aria-label="t('androidDownloads.quota')" />
        <div :class="$style['summary-meta']">
          <span v-if="!readyOnly">{{ t('androidPlayer.queueCount', { count: number.format(snapshot.pending_count ?? Math.max(0, snapshot.total - snapshot.ready_count)) }) }}</span>
          <span>{{ size(snapshot.saved_bytes) }} / {{ size(snapshot.settings.quota_bytes) }}</span>
        </div>
      </div>
      <p v-if="error || playError" role="alert" :class="$style.error">
        {{ t(error || playError) }}
      </p>
      <div :class="$style.actions">
        <UiButton :disabled="!snapshot?.ready_count || queueing" variant="primary" @click="play(false)">
          <Play :size="16" />{{ t('androidPlayer.playAll') }}
        </UiButton>
        <UiButton :disabled="!snapshot?.ready_count || queueing" @click="play(true)">
          <Shuffle :size="16" />{{ t('androidPlayer.shuffleAll') }}
        </UiButton>
      </div>
      <UiButton v-if="!readyOnly && canCancelAll" id="android-cancel-all-downloads" variant="ghost" :disabled="busy || moreBusy" @click="command({ action: 'cancel_all' })">
        <X :size="19" aria-hidden="true" />{{ t('downloadsCancelAll') }}
      </UiButton>
      <AndroidDownloadSettings v-if="!readyOnly" :snapshot="snapshot" :error="error" :busy="busy" :command="command">
        <label :class="$style.setting">
          <span>{{ t('androidDownloads.meteredRetry') }}</span>
          <input v-model="metered" type="checkbox">
        </label>
      </AndroidDownloadSettings>
      <p v-if="!rows.length && snapshot?.next_offset == null">
        {{ t('androidDownloads.empty') }}
      </p>
      <h2 v-if="rows.length" :class="$style['queue-heading']">
        {{ t(readyOnly ? 'androidMobile.saved' : 'downloadsQueue') }}
      </h2>
      <article v-for="row in rows" :key="row.recording_id" :class="$style.row">
        <div :class="$style.info">
          <AndroidMobileCover :id="row.recording_id" kind="recording" :artwork="row.cover" :class="$style.cover" />
          <div :class="$style.details">
            <button v-if="row.state === 'ready'" type="button" :class="$style['title-button']" @click="queue({source:'downloaded'},false,row.recording_id)">
              <strong>{{ row.title || t('androidDownloads.unknownTrack') }}</strong>
              <span :class="$style.artist">{{ row.artist }}</span>
            </button>
            <template v-else>
              <strong>{{ row.title || t('androidDownloads.unknownTrack') }}</strong>
              <span :class="$style.artist">{{ row.artist }}</span>
            </template>
            <span :class="[$style.state, { [$style.ready]: row.state === 'ready', [$style.error]: row.state === 'failed' }]">{{ t(`androidDownloads.states.${row.state}`) }}<template v-if="format(row.mime)"> · {{ format(row.mime) }}</template><template v-if="row.size"> · {{ size(row.bytes) }} / {{ size(row.size) }}</template></span>
            <progress v-if="row.size > 0 && row.state !== 'ready'" :value="row.bytes" :max="row.size" :aria-label="t('androidDownloads.progress')" />
            <span v-if="row.error" :class="$style.error">{{ t(downloadError(row.error)) }}</span>
            <AndroidSourceRequest v-if="row.acquisition && row.state !== 'ready'" :acquisition="row.acquisition" />
          </div>
        </div>
        <div :class="$style.controls">
          <UiIconButton v-if="row.state === 'ready'" :label="t('androidDownloads.remove')" :disabled="busy" @click="deleteId = row.recording_id">
            <Trash2 :size="20" />
          </UiIconButton>
          <UiIconButton v-else-if="['failed','canceled','paused'].includes(row.state)" :label="t('authRetry')" :disabled="busy" @click="command({ action: 'retry', recording_id: row.recording_id, allow_metered: metered })">
            <RotateCw :size="20" />
          </UiIconButton>
          <template v-else-if="!row.state.startsWith('removing')">
            <UiIconButton :label="t('androidDownloads.cancel')" :disabled="busy" @click="command({ action: 'cancel', recording_id: row.recording_id })">
              <X :size="20" />
            </UiIconButton>
            <UiIconButton v-if="row.state === 'waiting_wifi' && metered" :label="t('authRetry')" :disabled="busy" @click="command({ action: 'retry', recording_id: row.recording_id, allow_metered: true })">
              <Download :size="20" />
            </UiIconButton>
          </template>
        </div>
        <div v-if="row.state === 'ready' && deleteId !== row.recording_id" :class="$style.confirm">
          <span v-if="row.upgrade">{{ t(`androidDownloads.upgrades.${row.upgrade.state}`) }}</span>
          <span v-if="row.upgrade?.error" :class="$style.error">{{ t(downloadError(row.upgrade.error)) }}</span>
          <progress v-if="row.upgrade && upgrading(row.upgrade.state) && row.upgrade.size > 0" :value="row.upgrade.bytes" :max="row.upgrade.size" :aria-label="t('androidDownloads.progress')" />
          <UiButton v-if="!upgrading(row.upgrade?.state)" :disabled="busy" @click="command({ action: 'upgrade', recording_id: row.recording_id, allow_metered: metered })">
            {{ t('androidDownloads.upgrade') }}
          </UiButton>
          <template v-else>
            <UiButton v-if="row.upgrade?.state === 'waiting_wifi' && metered" :disabled="busy" @click="command({ action: 'upgrade', recording_id: row.recording_id, allow_metered: true })">
              {{ t('authRetry') }}
            </UiButton>
            <UiButton variant="ghost" :disabled="busy" @click="command({ action: 'cancel_upgrade', recording_id: row.recording_id })">
              {{ t('androidDownloads.cancelUpgrade') }}
            </UiButton>
          </template>
        </div>
        <div v-if="deleteId === row.recording_id" :class="$style.confirm">
          <span>{{ t('androidDownloads.removeConfirm') }}</span>
          <UiButton :disabled="busy" @click="command({ action: 'remove', recording_id: row.recording_id }); deleteId = undefined">
            {{ t('androidDownloads.remove') }}
          </UiButton>
          <UiButton variant="ghost" @click="deleteId = undefined">
            {{ t('devicePairCancel') }}
          </UiButton>
        </div>
      </article>
      <UiButton v-if="snapshot?.next_offset != null && error" :disabled="moreBusy" @click="more">
        {{ t('androidDownloads.more') }}
      </UiButton>
      <div v-else-if="snapshot?.next_offset != null" ref="sentinel" :class="$style.sentinel" aria-hidden="true" />
    </div>
    <div v-else id="android-download-tab-panel" role="tabpanel" :aria-labelledby="`android-download-tab-${selected}`">
      <AndroidMediaWorkPanel :key="selected" ref="mediaWork" :kind="selected" />
    </div>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.sentinel {
  block-size: 1px;
}

.title-button {
  @include type.text-align-start;

  display: grid;
  align-content: center;
  min-inline-size: 0;
  color: inherit;
  background: transparent;
  padding: 0;
  border: 0;
  min-block-size: 48px;
  overflow-wrap: anywhere;

  @include type.text-style(body);
  @include type.text-weight(bold);
}

.panel, .content {
  display: grid;
  gap: 8px;
  min-inline-size: 0;
}

.panel {
  margin-block-end: var(--space-md);
}

.tabs {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  align-items: stretch;
  gap: 2px;
  padding: 3px;
  border: var(--border-width) solid var(--glass-border);
  border-radius: var(--radius-pill);
  background: var(--color-field);
}

.tabs button {
  min-block-size: 48px;
  min-inline-size: 0;
  padding: 4px 2px;
  border: 0;
  border-radius: var(--radius-pill);
  background: transparent;
  color: var(--color-text-secondary);
  overflow-wrap: anywhere;

  @include type.text-style(label);
  @include type.text-weight(bold);
}

.tabs button[aria-selected='true'] {
  background: var(--fill-accent);
  color: var(--color-on-accent);
}

.queue-heading {
  margin: var(--space-sm) 0 0;

  @include type.text-heading(section);
}

.summary {
  display: grid;
  padding: 16px;
  gap: 8px;
  border: var(--border-width) solid var(--glass-border, var(--color-border));
  border-radius: var(--radius-control);
  background: var(--workspace-surface, var(--color-surface));
  background-image: var(--fill-panel);
}

.summary-meta {
  display: flex;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: var(--space-xs);
}

.summary span {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.summary strong {
  @include type.text-heading(section);
}

.summary progress,
.info progress,
.confirm progress {
  display: block;
  inline-size: 100%;
  block-size: 6px;
  appearance: none;
  border: 0;
  border-radius: var(--radius-pill);
  overflow: hidden;
  background: var(--color-field);
  accent-color: var(--color-accent);
}

.panel progress::-webkit-progress-bar {
  border-radius: var(--radius-pill);
  background: var(--color-field);
}

.panel progress::-webkit-progress-value {
  border-radius: var(--radius-pill);
  background: var(--color-accent);
}

.panel progress::-moz-progress-bar {
  border-radius: var(--radius-pill);
  background: var(--color-accent);
}

.panel p {
  margin: 0;
  color: var(--color-text-secondary);
}

.panel .error {
  color: var(--color-negative);
}

.actions, .controls {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs);
  align-items: center;
}

.actions button {
  flex: 1;
  min-block-size: 48px;
}

.setting {
  display: flex;
  justify-content: space-between;
  align-items: center;
  gap: var(--space-sm);
  min-block-size: 48px;
}

.setting span {
  overflow-wrap: anywhere;
}

.setting input {
  inline-size: 24px;
  block-size: 24px;
  accent-color: var(--color-accent);
}

.row {
  display: grid;
  grid-template-columns: minmax(0,1fr) auto;
  gap: var(--space-sm);
  align-items: center;
  padding: var(--space-sm);
  border: var(--border-width) solid var(--color-border);
  border-radius: var(--radius-control);
  background: var(--workspace-surface, var(--color-surface));
  background-image: var(--fill-panel);
}

.info {
  display: flex;
  align-items: center;
  gap: 10px;
  min-inline-size: 0;
}

.details {
  display: grid;
  gap: 2px;
  min-inline-size: 0;
  flex: 1;
  overflow-wrap: anywhere;
}

.artist {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.info span {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.info .state {
  @include type.text-weight(semibold);
}

.info .ready {
  color: var(--color-accent);
}

.controls button {
  min-block-size: 48px;
  min-inline-size: 48px;
}

.confirm {
  grid-column: 1 / -1;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-xs);
  padding-top: var(--space-xs);
  border-top: var(--border-width) solid var(--color-border);
}

.confirm > span {
  flex-basis: 100%;
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.confirm > button {
  min-block-size: 48px;
  flex: 1;
}

.cover {
  inline-size: 48px;
  block-size: 48px;
  flex: none;
  border-radius: var(--radius-artwork);
}
</style>
