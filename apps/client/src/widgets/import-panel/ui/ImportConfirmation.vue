<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { ImportJob, ImportJobInput } from '../model/importJobTypes'
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { readDownloads } from '../../../shared/platform'
import { UiButton, UiField, UiPanel, UiSwitch } from '../../../shared/ui'
import { useImportJobs } from '../model/importJobs'
import { canEditMatches, checkedCount, missingRows, preparingCount, readyCount } from '../model/importJobTypes'
import ImportCandidateCard from './ImportCandidateCard.vue'
import ImportMissingLookup from './ImportMissingLookup.vue'

const props = defineProps<ImportJobInput & { job?: ImportJob }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const manager = useImportJobs()
const { jobs, activeLine, activeJobId, available, storageFailed } = manager
const createdId = ref<string>()
const job = computed(() => props.job ?? jobs.value.find(item => item.id === createdId.value))
const draftTitle = ref(props.initialTitle.slice(0, 200))
const draftAlsoLike = ref(false)
const title = computed({
  get: () => job.value?.title ?? draftTitle.value,
  set: (value: string) => { if (job.value) manager.setTitle(job.value, value); else draftTitle.value = value },
})
const alsoLike = computed({
  get: () => job.value?.alsoLike ?? draftAlsoLike.value,
  set: (value: boolean) => { if (job.value) manager.setAlsoLike(job.value, value); else draftAlsoLike.value = value },
})
const report = computed(() => job.value?.report)
const busy = computed(() => !!job.value && ['queued', 'running', 'confirming'].includes(job.value.phase))
const review = computed(() => job.value?.phase === 'review')
const editable = computed(() => !!job.value && available.value && !storageFailed.value && canEditMatches(job.value))
const exactItems = computed(() => report.value?.preview.items.filter(item => item.state === 'exact') ?? [])
const reviewItems = computed(() => report.value?.preview.items.filter(item => item.state === 'probable' && !job.value?.autoSelected?.[item.line_id]) ?? [])
const automaticItems = computed(() => report.value?.preview.items.filter(item => item.state === 'probable' && !!job.value?.autoSelected?.[item.line_id]) ?? [])
const missing = computed(() => job.value ? missingRows(job.value) : [])
const found = computed(() => missing.value.filter(item => {
  const row = job.value?.rows[item.line_id]
  return row?.choices.length && !row.recordingId && !row.pending
}))
const noMatch = computed(() => missing.value.filter(item => {
  const row = job.value?.rows[item.line_id]
  return row && !row.choices.length && !row.recordingId && !row.pending
}))
const pending = computed(() => missing.value.filter(item => !job.value?.rows[item.line_id] || job.value.rows[item.line_id]?.pending))
const resolved = computed(() => missing.value.filter(item => job.value?.rows[item.line_id]?.recordingId))
type Filter = 'all' | 'found' | 'missing' | 'pending' | 'resolved'
const filter = ref<Filter>('found')
const limit = ref(25)
const reviewLimit = ref(20)
watch(filter, () => { limit.value = 25 })
const filters = computed<{ key: Filter; label: string }[]>(() => [
  { key: 'all', label: t('importJobAll') },
  { key: 'found', label: t('importJobChoices', { count: found.value.length }) },
  { key: 'missing', label: t('importJobNoChoices', { count: noMatch.value.length }) },
  { key: 'pending', label: t('importJobPending', { count: pending.value.length }) },
  { key: 'resolved', label: t('importJobResolved', { count: resolved.value.length }) },
])
const filtered = computed(() => ({ all: missing.value, found: found.value, missing: noMatch.value, pending: pending.value, resolved: resolved.value })[filter.value])
const downloadedIds = ref(new Set<string>())
watch(() => report.value?.preview.id, async (id) => {
  if (!id || !reviewItems.value.length) return
  const rows = await readDownloads().catch(() => [])
  if (report.value?.preview.id === id) downloadedIds.value = new Set((rows ?? []).map(item => item.recording_id))
}, { immediate: true })
const currentTitle = computed(() => activeJobId.value === job.value?.id ? missing.value.find(item => item.line_id === activeLine.value)?.payload.title : undefined)
const ready = computed(() => job.value ? readyCount(job.value) : 0)
const checked = computed(() => job.value ? checkedCount(job.value) : 0)

watch(() => props.initialTitle, value => { if (!job.value) draftTitle.value = value.slice(0, 200) })

function start() {
  createdId.value = manager.start({ source: props.source, items: props.items, initialTitle: props.initialTitle, sourceAlbums: props.sourceAlbums }, title.value, alsoLike.value)
}

function duration(ms?: number) {
  if (!ms) return '—'
  const seconds = Math.floor(ms / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}
</script>

<template>
  <UiPanel :class="$style.section" aria-labelledby="import-destination-heading">
    <div :class="$style.heading">
      <h2 id="import-destination-heading">{{ t(job ? 'importJobsHeading' : 'importDestination') }}</h2>
      <p>{{ t(job ? 'importJobStorageLocal' : 'importJobCreateHint') }}</p>
    </div>
    <UiField id="import-confirm-title" v-model="title" :label="t('importPlaylistName')" :max-length="200" :disabled="!!job && !editable" />
    <div v-if="!report?.previously_applied && job?.phase !== 'completed'" :class="$style.destination">
      <div>
        <label for="import-also-like">{{ t('importAlsoLike') }}</label>
        <p>{{ t(alsoLike ? 'importDestinationWithLikes' : 'importDestinationPlaylistOnly') }}</p>
      </div>
      <UiSwitch id="import-also-like" v-model="alsoLike" :label="t('importAlsoLike')" :disabled="!!job && !editable" />
    </div>
    <p v-if="items.length > 1000" role="alert">{{ t('importServerLimit') }}</p>
    <UiButton v-if="!job" variant="primary" :disabled="!available || storageFailed || jobs.length >= 8 || !items.length || items.length > 1000 || !title.trim()" @click="start">
      {{ t('importMatch') }}
    </UiButton>
    <template v-if="job">
      <div :class="$style.progress" role="status">
        <strong>{{ t('importJobProgress', { checked, total: job.items.length }) }}</strong>
        <progress :value="checked" :max="job.items.length" :aria-label="t('importJobProgress', { checked, total: job.items.length })" />
        <span v-if="currentTitle">{{ t('importJobCurrent', { title: currentTitle }) }}</span>
        <span v-else-if="busy">{{ t('importWorking') }}</span>
        <span>{{ t('importReadyCount', { ready, total: job.items.length }) }}</span>
        <span v-if="preparingCount(job)">{{ t('importJobPreparingCount', { count: preparingCount(job) }) }}</span>
      </div>
      <div :class="$style.actions">
        <UiButton v-if="job.phase === 'running' || job.phase === 'queued'" variant="soft" @click="manager.pause(job)">{{ t('importJobPause') }}</UiButton>
        <UiButton v-if="job.phase === 'paused' || job.phase === 'error'" :disabled="activeJobId === job.id" @click="manager.resume(job)">{{ t('importJobResume') }}</UiButton>
        <UiButton v-if="review && (noMatch.length || missing.some(item => job?.rows[item.line_id]?.failed))" variant="ghost" @click="manager.resume(job, true)">
          {{ t('importJobRetry') }}
        </UiButton>
      </div>
      <p v-if="storageFailed" role="alert">{{ t('importJobStorageFailed') }}</p>
      <p v-if="job.error" role="alert">{{ t('importRequestFailed') }}</p>
      <p v-if="report?.previously_applied" role="status">{{ t('importAlreadyApplied') }}</p>
      <template v-else-if="job.phase !== 'completed' && report">
        <details v-if="exactItems.length" :class="$style.details">
          <summary>{{ t('importExactList', { count: exactItems.length }) }}</summary>
          <ul>
            <li v-for="item in exactItems" :key="item.line_id">{{ item.payload.title }} — {{ item.payload.artists?.join(', ') }}</li>
          </ul>
        </details>
        <details v-if="automaticItems.length" :class="$style.details">
          <summary>{{ t('importJobAutomaticCount', { count: automaticItems.length }) }}</summary>
          <article v-for="item in automaticItems" :key="item.line_id" :class="$style.match">
            <strong>{{ item.payload.title }} — {{ item.payload.artists?.join(', ') }}</strong>
            <UiButton variant="ghost" :disabled="!editable" @click="manager.reviewAutomaticLocal(job, item.line_id)">{{ t('importJobChangeMatch') }}</UiButton>
          </article>
        </details>
        <details v-if="reviewItems.length" :class="$style.details" open>
          <summary>{{ t('importMatchProbable') }} ({{ reviewItems.length }})</summary>
          <p>{{ t('importCandidateHint') }}</p>
          <article v-for="item in reviewItems.slice(0, reviewLimit)" :key="item.line_id" :class="$style.match">
            <div :class="$style.heading">
              <strong>{{ item.payload.title }} — {{ item.payload.artists?.join(', ') }}</strong>
              <span>{{ t('importColumnAlbum') }}: {{ sourceAlbums?.[item.line_id] || t('importUnknownAlbum') }} · {{ duration(item.payload.duration_ms) }}</span>
            </div>
            <ImportCandidateCard
              v-for="candidate in item.candidates" :key="candidate.id" :candidate="candidate"
              :selected="job.selected[item.line_id] === candidate.id" :disabled="!editable"
              :downloaded="downloadedIds.has(candidate.id)" :distinguish-id="(item.candidates?.length ?? 0) > 1"
              @choose="manager.select(job, item.line_id, candidate.id)"
            />
            <UiButton variant="ghost" :disabled="!editable" @click="manager.select(job, item.line_id, '')">{{ t('importSkip') }}</UiButton>
          </article>
          <UiButton v-if="reviewItems.length > reviewLimit" variant="ghost" @click="reviewLimit += 20">{{ t('importJobShowMore') }}</UiButton>
        </details>
        <section v-if="missing.length" :class="$style.section" aria-labelledby="import-external-heading">
          <div :class="$style.heading">
            <h3 id="import-external-heading">{{ t('importJobMissingReview') }}</h3>
            <p>{{ t('importMissingHint') }}</p>
            <p v-if="editable && !review">{{ t('importJobChooseWhileSearching') }}</p>
          </div>
          <div :class="$style.actions">
            <UiButton v-for="option in filters" :key="option.key" :variant="filter === option.key ? 'primary' : 'ghost'" :aria-pressed="filter === option.key" @click="filter = option.key">
              {{ option.label }}
            </UiButton>
          </div>
          <ImportMissingLookup
            v-for="item in filtered.slice(0, limit)" :key="item.line_id" :item="item" :album="sourceAlbums?.[item.line_id]"
            :row="job.rows[item.line_id]" :active="activeJobId === job.id && activeLine === item.line_id" :disabled="!editable" @choose="manager.choose(job, item.line_id, $event)"
          />
          <p v-if="!filtered.length">{{ t('importJobNoItems') }}</p>
          <UiButton v-if="filtered.length > limit" variant="ghost" @click="limit += 25">{{ t('importJobShowMore') }}</UiButton>
        </section>
        <UiButton variant="primary" :disabled="!review || !ready || !title.trim() || storageFailed" @click="manager.apply(job)">
          {{ t('importConfirm') }}
        </UiButton>
      </template>
      <p v-if="job.result" role="status">{{ t('importFinished', { imported: job.result.imported.length, unresolved: job.result.unresolved.length }) }}</p>
      <p v-if="job.result?.like_failed?.length" role="alert">{{ t('importLikesFailed', { count: job.result.like_failed.length }) }}</p>
      <p v-if="job.syncFailed" role="alert">{{ t('importSyncFailed') }}</p>
    </template>
  </UiPanel>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.section, .heading, .progress {
  display: grid;
  gap: var(--space-sm);
}

.heading h2, .heading h3, .heading p, .destination p {
  margin: 0;
}

.heading p, .heading span, .destination p, .progress span {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.destination {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-md);
  padding: var(--space-sm);
  border-radius: var(--radius-control);
  background: var(--color-field);
}

.progress progress {
  inline-size: 100%;
  accent-color: var(--color-accent);
}

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs);
}

.match {
  display: grid;
  gap: var(--space-sm);
  padding-block: var(--space-sm);
  border-block-end: var(--border-width) solid var(--color-panel-border);
}

.details {
  padding: var(--space-sm);
  border: var(--border-width) solid var(--color-panel-border);
  border-radius: var(--radius-control);
}

.details summary {
  cursor: pointer;
}

.details ul {
  max-block-size: 16rem;
  overflow: auto;
  padding-inline-start: var(--space-lg);
}
</style>
