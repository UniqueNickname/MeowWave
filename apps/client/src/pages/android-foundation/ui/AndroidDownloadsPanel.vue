<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidDownloadControl, AndroidDownloadSnapshot, AndroidPlaybackSource, AndroidUpgrade } from '../../../shared/platform'
import { Download, Play, RotateCw, Shuffle, Trash2, X } from '@lucide/vue'
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiDisclosure, UiField, UiIconButton, UiPanel, UiSwitch } from '../../../shared/ui'
import { downloadError } from '../model/useAndroidDownloads'

const props = defineProps<{
  snapshot?: AndroidDownloadSnapshot
  error: string
  busy: boolean
  moreBusy: boolean
  readyOnly?: boolean
  command: (action: AndroidDownloadControl) => Promise<void>
  more: () => Promise<void>
  queue: (source: AndroidPlaybackSource, shuffle?: boolean, start?: string) => Promise<void>
}>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const autoLiked = ref(false)
const wifiOnly = ref(true)
const autoCleanup = ref(true)
const quota = ref('5')
const dirty = ref(false)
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
function restore() {
  if (!props.snapshot) return
  const settings = props.snapshot.settings
  autoLiked.value = settings.auto_liked
  wifiOnly.value = settings.wifi_only
  autoCleanup.value = settings.auto_cleanup
  quota.value = String(settings.quota_bytes / 1024 ** 3)
  dirty.value = false
}
watch(() => props.snapshot?.settings, () => { if (!dirty.value) restore() })
onMounted(() => {
  restore()
  observer = new IntersectionObserver(records => { if (records.some(row => row.isIntersecting)) void props.more() }, {rootMargin:'120px'})
  if (sentinel.value) observer.observe(sentinel.value)
})
watch(sentinel, (current,previous) => { if (previous) observer?.unobserve(previous); if (current) observer?.observe(current) })
watch(() => props.moreBusy, loading => {
  const box=sentinel.value?.getBoundingClientRect()
  if (!loading && !props.error && box && box.top < window.innerHeight+120 && box.bottom>=0 && props.snapshot?.next_offset!=null) void props.more()
})
onUnmounted(() => observer?.disconnect())
async function save() {
  const value = Number(quota.value)
  if (!Number.isFinite(value) || value < 0.25 || value > 200) return
  await props.command({ action: 'configure', auto_liked: autoLiked.value, wifi_only: wifiOnly.value, auto_cleanup: autoCleanup.value, quota_bytes: Math.round(value * 1024 ** 3) })
  if (!props.error) dirty.value = false
}
async function play(shuffle: boolean) {
  queueing.value = true
  playError.value = ''
  try { await props.queue({ source: 'downloaded' }, shuffle) }
  catch (reason) { playError.value = downloadError(reason) }
  finally { queueing.value = false }
}
</script>

<template>
  <UiPanel :class="$style.panel" :aria-busy="busy">
    <h2>{{ t(readyOnly ? 'androidMobile.saved' : 'androidDownloads.title') }}</h2>
    <p v-if="snapshot">
      {{ t('androidDownloads.summary', { count: snapshot.ready_count, size: size(snapshot.saved_bytes) }) }}
    </p>
    <p v-if="error || playError" role="alert" :class="$style.error">
      {{ t(error || playError) }}
    </p>
    <div :class="$style.actions">
      <UiButton :disabled="!snapshot?.ready_count || queueing" @click="play(false)">
        <Play :size="16" />{{ t('androidPlayer.playAll') }}
      </UiButton>
      <UiButton :disabled="!snapshot?.ready_count || queueing" @click="play(true)">
        <Shuffle :size="16" />{{ t('androidPlayer.shuffleAll') }}
      </UiButton>
    </div>
    <UiDisclosure v-if="!readyOnly" :label="t('androidDownloads.settings')">
      <div :class="$style.setting">
        <span>{{ t('androidDownloads.autoLiked') }}</span>
        <UiSwitch id="download-auto-liked" v-model="autoLiked" :disabled="busy || !snapshot" :label="t('androidDownloads.autoLiked')" @update:model-value="dirty = true" />
      </div>
      <div :class="$style.setting">
        <span>{{ t('androidDownloads.wifiOnly') }}</span>
        <UiSwitch id="download-wifi-only" v-model="wifiOnly" :disabled="busy || !snapshot" :label="t('androidDownloads.wifiOnly')" @update:model-value="dirty = true" />
      </div>
      <div :class="$style.setting">
        <span>{{ t('androidDownloads.autoCleanup') }}</span>
        <UiSwitch id="download-auto-cleanup" v-model="autoCleanup" :disabled="busy || !snapshot" :label="t('androidDownloads.autoCleanup')" @update:model-value="dirty = true" />
      </div>
      <UiField id="download-quota" v-model="quota" :label="t('androidDownloads.quota')" :disabled="busy || !snapshot" @update:model-value="dirty = true" />
      <UiButton :disabled="!dirty || busy || !(Number(quota) >= 0.25 && Number(quota) <= 200)" @click="save">
        {{ t('autoDownloadSave') }}
      </UiButton>
    </UiDisclosure>
    <label v-if="!readyOnly" :class="$style.setting">
      <span>{{ t('androidDownloads.meteredRetry') }}</span>
      <input v-model="metered" type="checkbox">
    </label>
    <p v-if="!rows.length && snapshot?.next_offset == null">
      {{ t('androidDownloads.empty') }}
    </p>
    <article v-for="row in rows" :key="row.recording_id" :class="$style.row">
      <div :class="$style.info">
        <img v-if="row.cover" :src="row.cover" alt="" :class="$style.cover">
        <button v-if="row.state === 'ready'" type="button" :class="$style['title-button']" @click="queue({source:'downloaded'},false,row.recording_id)">
          {{ row.title || t('androidDownloads.unknownTrack') }}
        </button><strong v-else>{{ row.title || t('androidDownloads.unknownTrack') }}</strong>
        <span>{{ row.artist }}</span>
        <span>{{ t(`androidDownloads.states.${row.state}`) }}<template v-if="format(row.mime)"> · {{ format(row.mime) }}</template><template v-if="row.size"> · {{ size(row.bytes) }} / {{ size(row.size) }}</template></span>
        <progress v-if="row.size > 0 && row.state !== 'ready'" :value="row.bytes" :max="row.size" :aria-label="t('androidDownloads.progress')" />
        <span v-if="row.error" :class="$style.error">{{ t(downloadError(row.error)) }}</span>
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
  </UiPanel>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.sentinel {
  block-size: 1px;
}

.title-button {
  @include type.text-align-start;

  color: inherit;
  background: transparent;
  padding: 0;
  border: 0;
  min-block-size: 48px;

  @include type.text-inherit; @include type.text-weight(bold);
}

.panel {
  display: grid;
  gap: var(--space-md);
  margin-block-end: var(--space-md);
}

.panel h2 {
  margin: 0;

  @include type.text-heading(section);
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

.setting button {
  min-block-size: 38px;
  min-inline-size: 48px;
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
  background: var(--color-field);
}

.info {
  display: grid;
  gap: var(--space-xs);
  min-inline-size: 0;
  overflow-wrap: anywhere;
}

.info span {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.info progress {
  inline-size: 100%;
  accent-color: var(--color-accent);
}

.controls button {
  min-block-size: 48px;
  min-inline-size: 48px;
}

.confirm {
  grid-column: 1 / -1;
  display: grid;
  gap: var(--space-xs);
}

.cover {
  inline-size: 48px;
  block-size: 48px;
  border-radius: var(--radius-control);
  object-fit: cover;
}
</style>
