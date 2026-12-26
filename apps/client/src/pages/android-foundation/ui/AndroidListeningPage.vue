<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidDownloadSnapshot, AndroidHistory, AndroidPlaybackSource, AndroidStat, AndroidStatDimension, AndroidTrack } from '../../../shared/platform'
import { computed, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { androidAccount, androidBrowse, androidPersonal } from '../../../shared/platform'
import { UiButton } from '../../../shared/ui'
import { useMobilePage } from '../model/useMobilePage'
import AndroidMobileCover from './AndroidMobileCover.vue'

const props = defineProps<{ mode: 'history' | 'statistics', busy: boolean, offline?: boolean, downloadSummary?: AndroidDownloadSnapshot, queue: (source: AndroidPlaybackSource, shuffle?: boolean, start?: string) => Promise<void> }>()
const { t,locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const formatNumber = computed(() => new Intl.NumberFormat(locale.value,{maximumFractionDigits:2}))
function storageSize(bytes:number) { return bytes >= 1024 ** 3 ? `${formatNumber.value.format(bytes / 1024 ** 3)} GiB` : `${formatNumber.value.format(bytes / 1024 ** 2)} MiB` }
const periods = [7,30,90,null] as const
const period = ref<7 | 30 | 90 | null>(30)
const dimension = ref<AndroidStatDimension>('recording')
const metadata = ref<Record<string, {title:string,artist?:string}>>({})
const pending = new Set<string>()
const cached=ref(false)
const history = useMobilePage<AndroidHistory>(async cursor => { const page=await androidPersonal.history(cursor,props.offline);cached.value=page.cached===true;return page }, row => row.id)
const stats = useMobilePage<AndroidStat>(async cursor => { const page=await androidPersonal.stats(dimension.value,period.value,cursor,props.offline);cached.value=page.cached===true;return page }, row => row.key)
const { rows: historyRows, next: historyNext, busy: historyBusy, error: historyError, sentinel: historySentinel, load: loadHistory } = history
const { rows: statRows, next: statsNext, busy: statsBusy, error: statsError, sentinel: statsSentinel, load: loadStats } = stats
const time = (ms: number) => t('androidPersonal.listenedMinutes',{count:Math.floor(ms/60000)})
const prettyDate = (date: string) => new Date(date).toLocaleString(locale.value,{day:'numeric',month:'short',hour:'2-digit',minute:'2-digit'})
async function recording(id: string) {
  const key=`recording:${id}`
  if(metadata.value[key] || pending.has(key)) return
  pending.add(key)
  try {
    const result = await androidAccount.recording(id)
    const track = result.recording as AndroidTrack | null
    if(track) metadata.value={...metadata.value,[key]:{title:track.title,artist:track.artists?.map(row=>row.name).join(', ')}}
  } catch { /* Leave a localized unknown title when metadata is not cached. */ }
  finally { pending.delete(key) }
}
async function artist(id: string) {
  const key=`artist:${id}`
  if(metadata.value[key] || pending.has(key)) return
  pending.add(key)
  try { const row=await androidBrowse.artist(id); if(row.name)metadata.value={...metadata.value,[key]:{title:row.name}} }
  catch { /* Not available offline. */ }
  finally { pending.delete(key) }
}
watch(historyRows, rows => { for(const row of rows) void recording(row.recording_id) })
watch(statRows, rows => { for(const row of rows) { if(row.dimension==='recording')void recording(row.key);if(row.dimension==='artist')void artist(row.key) } })
watch([period,dimension],()=>{if(props.mode==='statistics')void loadStats(true)})
const historyView = computed(()=>historyRows.value.map(row=>({row,meta:metadata.value[`recording:${row.recording_id}`]})))
function statName(row: AndroidStat) {
  if(row.dimension==='context') {
    const kind=row.key.split('/')[0] ?? 'queue'
    const keys: Record<string,string>={ track:'androidMobile.tracks', album:'androidMobile.album',artist:'androidMobile.artist',liked:'androidMobile.liked',playlist:'androidMobile.playlists',radio:'androidMobile.radio',mix:'androidPersonal.daily_mix',weekly:'androidPersonal.weekly_releases',thematic:'androidPersonal.thematic',acoustic:'androidPersonal.acoustic',discovery:'androidPersonal.discovery',forgotten:'androidPersonal.forgotten',queue:'androidMobile.queue' }
    return t(keys[kind] ?? 'androidPersonal.other')
  }
  return metadata.value[`${row.dimension}:${row.key}`]?.title ?? t('androidMobile.unknown')
}
onMounted(()=>{if(props.mode==='history')void loadHistory(true);else void loadStats(true)})
</script>

<template>
  <div :class="$style.panel">
    <p v-if="cached" role="status">
      {{ t('androidPersonal.cached') }}
    </p>
    <template v-if="mode === 'history'">
      <p v-if="historyError" role="alert">
        {{ t('androidPersonal.unavailable') }} <UiButton @click="loadHistory(true)">
          {{ t('authRetry') }}
        </UiButton>
      </p>
      <p v-else-if="historyBusy && !historyRows.length">
        {{ t('androidMobile.loading') }}
      </p>
      <p v-else-if="!historyRows.length">
        {{ t('androidPersonal.noHistory') }}
      </p>
      <button v-for="{row,meta} in historyView" :key="row.id" :class="$style.row" :disabled="busy" @click="queue({source:'single',recording_id:row.recording_id})">
        <span :class="$style.cover"><AndroidMobileCover :id="row.recording_id" kind="recording" /></span>
        <span :class="$style.text"><strong>{{ meta?.title ?? t('androidMobile.unknown') }}</strong><span>{{ meta?.artist }}</span><span>{{ prettyDate(row.started_at) }}</span></span>
        <span>{{ time(row.listened_ms) }}</span>
      </button>
      <div v-if="historyNext" ref="historySentinel" :class="$style.sentinel" />
    </template>
    <template v-else>
      <div v-if="downloadSummary" :class="$style['device-summary']">
        <h2>{{ t('androidPersonal.onThisDevice') }}</h2>
        <span>{{ t('androidDownloads.summary',{count:formatNumber.format(downloadSummary.ready_count),size:storageSize(downloadSummary.saved_bytes)}) }}</span>
        <progress :value="downloadSummary.saved_bytes" :max="downloadSummary.settings.quota_bytes" :aria-label="t('androidDownloads.quota')" />
      </div>
      <div :class="$style.filters">
        <UiButton v-for="value in periods" :key="value ?? 0" :aria-pressed="period === value" :variant="period === value ? 'primary' : 'soft'" @click="period = value">
          {{ value ? t('androidPersonal.days',{count:value}) : t('androidPersonal.allTime') }}
        </UiButton>
      </div>
      <div :class="$style.filters">
        <UiButton v-for="value in (['recording','artist','context'] as const)" :key="value" :aria-pressed="dimension === value" :variant="dimension === value ? 'primary' : 'soft'" @click="dimension = value">
          {{ t(`androidPersonal.stat_${value}`) }}
        </UiButton>
      </div>
      <p v-if="statsError" role="alert">
        {{ t('androidPersonal.unavailable') }} <UiButton @click="loadStats(true)">
          {{ t('authRetry') }}
        </UiButton>
      </p>
      <p v-else-if="statsBusy && !statRows.length">
        {{ t('androidMobile.loading') }}
      </p>
      <p v-else-if="!statRows.length">
        {{ t('androidPersonal.noHistory') }}
      </p>
      <article v-for="row in statRows" :key="row.key" :class="$style.row">
        <span v-if="row.dimension === 'recording' || row.dimension === 'artist'" :class="$style.cover"><AndroidMobileCover :id="row.key" :kind="row.dimension" /></span>
        <span :class="$style.text"><strong>{{ statName(row) }}</strong><span>{{ t('androidPersonal.listenedCount',{count:row.qualified}) }}</span></span><strong>{{ time(row.listened_ms) }}</strong>
      </article>
      <div v-if="statsNext" ref="statsSentinel" :class="$style.sentinel" />
    </template>
  </div>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;
@use './mobile-browse' as browse;

.panel {
  @include browse.panel(14px);

  display:grid;
  gap:6px;
  min-inline-size:0;
}

.device-summary {
  display: grid;
  gap: 12px;
  padding: 6px 6px 20px;
  border-block-end: 1px solid var(--glass-border);
  margin-block-end: 10px;
}

.device-summary h2 {
  margin: 0;

  @include type.text-heading(section);
}

.device-summary span {
  color: var(--color-text-secondary);

  @include type.text-style(action);
}

.device-summary progress {
  inline-size: 100%;
  block-size: 6px;
  accent-color: var(--color-accent);
}

.filters {
  display:flex;
  gap:0;
  min-inline-size:0;
  overflow-x:auto;
  scrollbar-width:none;
}

.row {
  display:flex;
  align-items:center;
  gap:0;
  min-block-size:58px;
  color:inherit;
  background:transparent;
  border:0;
  padding:4px 0;

  @include type.text-inherit; @include type.text-align-start;
}

.cover {
  flex:0 0 48px;

  --mobile-cover-radius:10px;
}

.text {
  display:grid;
  gap:2px;
  flex:1;
  min-inline-size:0;
}

.text strong,.text span {
  white-space:nowrap;
  overflow:hidden;
  text-overflow:ellipsis;
}

.text span,.row > span:last-child:not(.text) {
  color:var(--color-text-secondary);

  @include type.text-style(secondary);
}

.sentinel {
  block-size:1px;
}

.filters > button {
  flex:none;
  min-block-size:48px;
  border-radius:var(--radius-pill);
}

.filters > * + * {
  margin-inline-start: 6px;
}

.row > * + * {
  margin-inline-start: 10px;
}
</style>
