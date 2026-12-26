<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { RecommendationJob, RecommendationJobInput } from '../../../shared/platform'
import type { RecommendationStation } from '../../../shared/platform/recommendations'
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { changeRecommendationJob, enqueueRecommendationJobs, readRecommendationJobs } from '../../../shared/platform'
import { readRecommendationStations } from '../../../shared/platform/recommendations'
import { UiButton, UiModal, UiSelect, UiSkeleton } from '../../../shared/ui'

type Target = RecommendationJobInput['target']
type ResultKind = 'daily_mix' | 'weekly_releases'
const emit = defineEmits<{ openCollection: [kind: ResultKind, id: string] }>()
const targets = ['daily_mix', 'weekly_releases', 'thematic', 'acoustic', 'discovery', 'forgotten', 'radio_station', 'all_radio', 'all_periodic'] as const satisfies readonly Target[]
const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const target = ref<Target>('daily_mix')
const selectedStation = ref('')
const stations = ref<RecommendationStation[]>([])
const jobs = ref<RecommendationJob[]>([])
const loaded = ref(false)
const busy = ref(false)
const reading = ref(false)
const loadingStations = ref(false)
const failure = ref(false)
const stationFailure = ref(false)
const confirming = ref<RecommendationJobInput>()
const pickerOpen = ref(false)
const modalPicker = ref(false)
function open() {
  if (modalPicker.value) pickerOpen.value = true
  else document.getElementById('rec-manual-heading')?.scrollIntoView({ block: 'start', behavior: 'instant' })
}
defineExpose({ open })
const requestIds = new Map<string, string>()
const options = computed(() => targets.map(value => ({ value, label: t(`recManual.target.${value}`) })))
const stationOptions = computed(() => stations.value.map(station => ({
  value: station.id, label: station.title?.trim() || t('recManual.untitled'),
})))
let alive = true
let timer: ReturnType<typeof setInterval> | undefined
onMounted(() => {
  modalPicker.value = document.documentElement.hasAttribute('data-ambient-desktop') && window.matchMedia('(min-width: 1000px)').matches
  void refresh()
  timer = setInterval(() => { if (!document.hidden && !busy.value) void refresh() }, 5_000)
})
onBeforeUnmount(() => { alive = false; clearInterval(timer) })
watch(target, value => { if (value === 'radio_station' && !stations.value.length) void loadStations() })

async function loadStations() {
  if (loadingStations.value) return
  loadingStations.value = true
  stationFailure.value = false
  try {
    const rows = new Map<string, RecommendationStation>()
    const seen = new Set<string>()
    let cursor: string | undefined
    do {
      const page = await readRecommendationStations(cursor)
      if (!alive) return
      for (const station of page.items) rows.set(station.id, station)
      cursor = page.next_cursor
      if (page.cached || (cursor && seen.has(cursor))) break
      if (cursor) seen.add(cursor)
    } while (cursor)
    stations.value = [...rows.values()]
    if (!rows.has(selectedStation.value)) selectedStation.value = stations.value[0]?.id ?? ''
  } catch {
    if (alive) stationFailure.value = true
  } finally {
    if (alive) loadingStations.value = false
  }
}

async function refresh() {
  if (reading.value) return
  reading.value = true
  try {
    const result = await readRecommendationJobs()
    if (!alive) return
    jobs.value = result.items
    loaded.value = true
  } catch {
    if (alive && !loaded.value) failure.value = true
  } finally {
    if (alive) reading.value = false
  }
}

async function mutate(fingerprint: string, action: (requestId: string) => Promise<unknown>) {
  if (busy.value) return
  const requestId = requestIds.get(fingerprint) ?? crypto.randomUUID()
  requestIds.set(fingerprint, requestId)
  busy.value = true
  failure.value = false
  try {
    await action(requestId)
    if (!alive) return
    requestIds.delete(fingerprint)
    await refresh()
  } catch {
    if (alive) failure.value = true
  } finally {
    if (alive) busy.value = false
  }
}

function enqueue(input: RecommendationJobInput) {
  confirming.value = undefined
  return mutate(JSON.stringify(input), id => enqueueRecommendationJobs(input, id))
}

function schedule() {
  if (target.value === 'radio_station' && !selectedStation.value) return
  pickerOpen.value = false
  if (target.value === 'all_periodic' || target.value === 'all_radio') {
    confirming.value = { target: target.value, confirm_bulk: true }
    return
  }
  void enqueue(target.value === 'radio_station' ? { target: target.value, station_id: selectedStation.value } : { target: target.value })
}

function jobTitle(job: RecommendationJob) {
  const kind = job.kind === 'radio_snapshots'
    ? job.slot.startsWith('single/') ? 'radio_station' : 'all_radio'
    : targets.find(key => key === job.kind)
  return kind ? t(`recManual.target.${kind}`) : job.kind
}

function format(value: string) {
  return new Intl.DateTimeFormat(locale.value, { dateStyle: 'short', timeStyle: 'short' }).format(new Date(value))
}

function failureMessage(code: string) {
  if (code === 'SNAPSHOT_DB_BUSY') return t('recManual.busyDatabase')
  if (code === 'SNAPSHOT_TIMEOUT') return t('recManual.generationTimeout')
  if (code === 'RECOMMENDATION_NO_NEW_SNAPSHOT') return t('recManual.noNewSnapshot')
  return t('recManual.failedAttempt')
}

function openResult(job: RecommendationJob) {
  if (job.collection_id && (job.kind === 'daily_mix' || job.kind === 'weekly_releases')) {
    emit('openCollection', job.kind, job.collection_id)
  }
}

function change(operation: 'cancel' | 'retry', job: RecommendationJob) {
  return mutate(`${operation}:${job.id}:${job.revision}`, id => changeRecommendationJob(operation, job.id, id))
}
</script>

<template>
  <section aria-labelledby="rec-manual-heading" :class="$style.section">
    <h2 id="rec-manual-heading">
      {{ t('recManual.title') }}
    </h2>
    <div :class="$style.panel">
      <p :class="$style.intro">
        {{ t('recManual.help') }}
      </p>
      <UiButton v-if="modalPicker" variant="ghost" :class="$style.launch" :disabled="busy || !loaded" @click="open">
        {{ t('recManual.selection') }}
      </UiButton>
      <div v-else :class="$style.actions">
        <div :class="$style.field">
          <label for="rec-manual-target">{{ t('recManual.selection') }}</label>
          <UiSelect id="rec-manual-target" v-model="target" :label="t('recManual.selection')" :options="options" :disabled="busy" />
        </div>
        <div v-if="target === 'radio_station' && stationOptions.length" :class="$style.field">
          <label for="rec-manual-station">{{ t('recManual.station') }}</label>
          <UiSelect id="rec-manual-station" v-model="selectedStation" :label="t('recManual.station')" :options="stationOptions" :disabled="busy" />
        </div>
        <UiButton variant="primary" :disabled="busy || !loaded || (target === 'radio_station' && !selectedStation)" @click="schedule">
          {{ t('recManual.enqueue') }}
        </UiButton>
      </div>
      <p v-if="!modalPicker && target === 'radio_station' && !loadingStations && !stationFailure && !stationOptions.length">
        {{ t('recManual.noStations') }}
      </p>
      <UiButton v-if="!modalPicker && target === 'radio_station' && stationFailure" @click="loadStations">
        {{ t('authRetry') }}
      </UiButton>
      <p v-if="failure" role="alert">
        {{ t('recManual.error') }}
      </p>
      <UiButton v-if="!loaded && failure" @click="refresh">
        {{ t('authRetry') }}
      </UiButton>
      <UiSkeleton v-if="!loaded && reading" />
      <p v-else-if="loaded && !jobs.length" :class="$style.empty">
        {{ t('recManual.empty') }}
      </p>
      <ul v-else :class="$style.jobs">
        <li v-for="job in jobs" :key="job.id" :class="$style.job">
          <div>
            <strong>{{ jobTitle(job) }}</strong> · {{ t(`recManual.status.${job.status}`) }}
            <p :class="$style.timestamps">
              <span v-if="job.enqueued_at">{{ t('recManual.queuedAt', { time: format(job.enqueued_at) }) }} </span>
              <span v-if="job.last_started_at">{{ t('recManual.startedAt', { time: format(job.last_started_at) }) }} </span>
              <span v-if="job.finished_at">{{ t('recManual.finishedAt', { time: format(job.finished_at) }) }}</span>
              <span v-if="job.status === 'retry'">{{ t('recManual.retryAt', { time: format(job.next_attempt_at) }) }}</span>
            </p>
            <p v-if="job.progress">
              {{ t('recManual.radioProgress', job.progress) }}
            </p>
            <p v-if="job.pending_rerun">
              {{ t('recManual.pendingRerun') }}
            </p>
            <p v-if="job.error_code && ['failed', 'retry'].includes(job.status)">
              {{ failureMessage(job.error_code) }}
            </p>
          </div>
          <UiButton v-if="job.status === 'succeeded' && job.collection_id" @click="openResult(job)">
            {{ t('recManual.openCollection') }}
          </UiButton>
          <UiButton v-else-if="['queued', 'running', 'retry'].includes(job.status)" :disabled="busy" @click="change('cancel', job)">
            {{ t('recManual.cancelJob') }}
          </UiButton>
          <UiButton v-else-if="['failed', 'cancelled'].includes(job.status)" :disabled="busy" @click="change('retry', job)">
            {{ t('authRetry') }}
          </UiButton>
        </li>
      </ul>
    </div>
    <UiModal :open="pickerOpen" :aria-label="t('recManual.title')" size="wide" :class="$style.picker" @close="pickerOpen = false">
      <h2>{{ t('recManual.title') }}</h2>
      <p :class="$style.intro">
        {{ t('recManual.help') }}
      </p>
      <fieldset :class="$style.targets">
        <legend>{{ t('recManual.selection') }}</legend>
        <label v-for="option in options" :key="option.value" :class="$style.target">
          <input v-model="target" type="radio" name="rec-manual-target" :value="option.value" :disabled="busy">
          <span>{{ option.label }}</span>
        </label>
      </fieldset>
      <div v-if="target === 'radio_station' && stationOptions.length" :class="$style.field">
        <label for="rec-manual-station">{{ t('recManual.station') }}</label>
        <UiSelect id="rec-manual-station" v-model="selectedStation" :label="t('recManual.station')" :options="stationOptions" :disabled="busy" />
      </div>
      <p v-if="target === 'radio_station' && !loadingStations && !stationFailure && !stationOptions.length">
        {{ t('recManual.noStations') }}
      </p>
      <UiButton v-if="target === 'radio_station' && stationFailure" @click="loadStations">
        {{ t('authRetry') }}
      </UiButton>
      <div :class="$style['picker-actions']">
        <UiButton variant="ghost" @click="pickerOpen = false">
          {{ t('recAdmin.cancel') }}
        </UiButton>
        <UiButton variant="primary" :disabled="busy || !loaded || (target === 'radio_station' && !selectedStation)" @click="schedule">
          {{ t('recManual.enqueue') }}
        </UiButton>
      </div>
    </UiModal>
    <UiModal :open="Boolean(confirming)" :aria-label="t('recManual.confirm')" @close="confirming = undefined">
      <h2>{{ t('recManual.confirm') }}</h2>
      <p>{{ t('recManual.confirmBody') }}</p>
      <div :class="$style.actions">
        <UiButton autofocus @click="confirming = undefined">
          {{ t('recAdmin.cancel') }}
        </UiButton>
        <UiButton variant="primary" :disabled="!confirming || busy" @click="confirming && enqueue(confirming)">
          {{ t('recManual.enqueue') }}
        </UiButton>
      </div>
    </UiModal>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.section, .panel, .jobs {
  display: grid;
  min-inline-size: 0;
}

.section {
  margin-block-start: var(--space-md);
  padding-block-start: var(--space-md);
  border-block-start: var(--border-width) solid var(--color-border);
  gap: var(--space-sm);
}

.section > h2 {
  @include type.text-heading(section);
}

.panel {
  gap: var(--space-md);
}

.intro, .empty, .field label {
  @include type.text-style(secondary);

  color: var(--color-text-secondary);
}

.intro {
  max-inline-size: 65ch;
}

.field {
  display: grid;
  gap: var(--space-xs);
  inline-size: min(20rem, 100%);
  min-inline-size: 0;
}

.actions, .job {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-sm);
}

.actions {
  align-items: end;
  gap: var(--space-sm) var(--space-md);
}

.job {
  justify-content: space-between;
  padding-block: var(--space-xs);
}

.timestamps {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs) var(--space-sm);
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.jobs {
  gap: var(--space-sm);
  margin: 0;
  padding: 0;
  list-style: none;
}

.launch {
  justify-self: start;
}

.picker {
  display: grid;
  gap: var(--space-md);
  inline-size: min(620px, calc(100% - 2rem));
}

.picker :is(h2, p) {
  margin: 0;
}

.targets {
  display: grid;
  gap: 4px;
  min-inline-size: 0;
  margin: 0;
  padding: 0;
  border: 0;
}

.targets legend {
  margin-block-end: 8px;

  @include type.text-weight(semibold);
}

.target {
  display: flex;
  align-items: center;
  gap: var(--space-sm);
  padding: 10px 12px;
  border-radius: var(--radius-control);
  cursor: pointer;
}

.target:has(input:checked) {
  background: var(--color-selected);
  color: var(--color-accent);
}

.target input {
  accent-color: var(--color-accent);
}

.picker-actions {
  display: flex;
  flex-wrap: wrap;
  justify-content: flex-end;
  gap: var(--space-sm);
}
</style>
