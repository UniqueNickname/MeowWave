<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { ImportJob, ImportJobInput } from '../model/importJobTypes'
import type { ReviewCandidate, ReviewState } from '../model/importReview'
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import { readDownloads, readImportMetadataConfig } from '../../../shared/platform'
import { notify, UiButton, UiField, UiPanel, UiSwitch } from '../../../shared/ui'
import { useImportJobs } from '../model/importJobs'
import { automaticCollectionSource, canEditMatches, checkedCount, fileCollectionSource, preparingCount, readyCount } from '../model/importJobTypes'
import { importReviewRows } from '../model/importReview'
import { estimateYandexMinutes } from '../model/yandexTiming'
import ImportDiagnosticsPanel from './ImportDiagnosticsPanel.vue'
import ImportReviewRow from './ImportReviewRow.vue'

const props = defineProps<ImportJobInput & { job?: ImportJob }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const manager = useImportJobs()
const { jobs, activeLine, activeArtist, activeStage, activeJobId, available, storageFailed, logDirectory, logFailed } = manager
const router = useRouter()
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
const downloadedIds = ref(new Set<string>())
const rows = computed(() => job.value ? importReviewRows(job.value, downloadedIds.value) : [])
type Filter = 'all' | ReviewState
const filter = ref<Filter>('found')
const limit = ref(25)
watch(filter, () => { limit.value = 25 })
const filters = computed<{ key: Filter; label: string }[]>(() => [
  { key: 'all', label: t('importJobAll') },
  { key: 'found', label: t('importJobChoices', { count: rows.value.filter(row => row.state === 'found').length }) },
  { key: 'missing', label: t('importJobNoChoices', { count: rows.value.filter(row => row.state === 'missing').length }) },
  { key: 'pending', label: t('importJobPending', { count: rows.value.filter(row => row.state === 'pending').length }) },
  { key: 'resolved', label: t('importJobResolved', { count: rows.value.filter(row => row.state === 'resolved').length }) },
  { key: 'skipped', label: t('importJobSkippedCount', { count: rows.value.filter(row => row.state === 'skipped').length }) },
])
const filtered = computed(() => filter.value === 'all' ? rows.value : rows.value.filter(row => row.state === filter.value))
const retryable = computed(() => rows.value.some(row => row.state !== 'skipped' && row.lookup && (row.state === 'missing' || row.lookup.failed)))
watch(() => report.value?.preview.id, async (id) => {
  if (!id) return
  const downloads = await readDownloads().catch(() => [])
  if (report.value?.preview.id === id) downloadedIds.value = new Set((downloads ?? []).map(item => item.recording_id))
}, { immediate: true })
const currentTitle = computed(() => activeJobId.value === job.value?.id ? rows.value.find(row => row.item.line_id === activeLine.value)?.item.payload.title : undefined)

function choose(line: string, candidate: ReviewCandidate) {
  if (!job.value) return
  if (candidate.target.kind === 'local') manager.select(job.value, line, candidate.target.id)
  else manager.choose(job.value, line, candidate.target.choice)
}
const ready = computed(() => job.value ? readyCount(job.value) : 0)
const checked = computed(() => job.value ? checkedCount(job.value) : 0)
const fileAiEnabled = ref(false)
watch(() => job.value ? null : props.source, async (source, _, onCleanup) => {
  fileAiEnabled.value = false
  if (!source || !fileCollectionSource(source) || automaticCollectionSource(source)) return
  let current = true
  onCleanup(() => { current = false })
  const config = await readImportMetadataConfig().catch(() => null)
  if (current) fileAiEnabled.value = config?.ai_enabled === true
}, { immediate: true })
const yandex = computed(() => job.value ? !!job.value.autoYandex : automaticCollectionSource(props.source, fileAiEnabled.value))
const currentStage = computed(() => activeJobId.value === job.value?.id ? activeStage.value : null)
const eta = computed(() => job.value ? estimateYandexMinutes(job.value) : undefined)
const missing = computed(() => Object.values(job.value?.yandexDone ?? {}).filter(state => state === 'missing').length)
const unavailable = computed(() => Object.values(job.value?.yandexDone ?? {}).filter(state => state === 'unavailable').length)
function openPlaylist() {
  const id = job.value?.result?.playlist.id ?? job.value?.report?.previously_applied?.playlist_id
  if (id) void router.push({ name: 'playlist', params: { id } })
}

watch(() => props.initialTitle, value => { if (!job.value) draftTitle.value = value.slice(0, 200) })

const starting = ref(false)
async function start() {
  if (starting.value) return
  starting.value = true
  const config = await readImportMetadataConfig().catch(() => null)
  starting.value = false
  if (config?.ai_enabled === false) notify.error(t('discographyAiDisabled'))
  if (config) fileAiEnabled.value = config.ai_enabled === true
  createdId.value = manager.start({ source: props.source, items: props.items, initialTitle: props.initialTitle, sourceAlbums: props.sourceAlbums }, title.value, alsoLike.value, fileAiEnabled.value)
}
</script>

<template>
  <UiPanel :class="$style.section" aria-labelledby="import-destination-heading">
    <div :class="$style.heading">
      <h2 id="import-destination-heading">
        {{ job && yandex ? job.title : t(job ? 'importJobsHeading' : 'importDestination') }}
      </h2>
      <p v-if="!job || !yandex">
        {{ t(yandex ? 'importYandexAutomaticHint' : job ? 'importJobStorageLocal' : 'importJobCreateHint') }}
      </p>
    </div>
    <UiField v-if="!job || !yandex" id="import-confirm-title" v-model="title" :label="t('importPlaylistName')" :max-length="200" :disabled="!!job && !editable" />
    <div v-if="(!job || !yandex) && !report?.previously_applied && job?.phase !== 'completed'" :class="$style.destination">
      <div>
        <label for="import-also-like">{{ t('importAlsoLike') }}</label>
        <p>{{ t(alsoLike ? 'importDestinationWithLikes' : 'importDestinationPlaylistOnly') }}</p>
      </div>
      <UiSwitch id="import-also-like" v-model="alsoLike" :label="t('importAlsoLike')" :disabled="!!job && !editable" />
    </div>
    <p v-if="items.length > 1000" role="alert">
      {{ t('importServerLimit') }}
    </p>
    <UiButton v-if="!job" variant="primary" :disabled="starting || !available || storageFailed || jobs.length >= 8 || !items.length || items.length > 1000 || !title.trim()" @click="start">
      {{ t(yandex ? 'importConfirm' : 'importMatch') }}
    </UiButton>
    <template v-if="job">
      <div :class="$style.progress" role="status">
        <strong>{{ t('importJobProgress', { checked, total: job.items.length }) }}</strong>
        <progress :value="checked" :max="job.items.length" :aria-label="t('importJobProgress', { checked, total: job.items.length })" />
        <span v-if="yandex && currentStage === 'artist' && activeArtist">{{ t('importYandexArtistProgress', { artist: activeArtist }) }}</span>
        <span v-else-if="yandex && currentStage === 'publish' && currentTitle">{{ t('importYandexPublishProgress', { title: currentTitle }) }}</span>
        <span v-else-if="yandex && currentTitle">{{ t('importYandexTrackProgress', { title: currentTitle }) }}</span>
        <span v-else-if="currentTitle">{{ t('importJobCurrent', { title: currentTitle }) }}</span>
        <span v-else-if="busy">{{ t('importWorking') }}</span>
        <span v-if="yandex && busy">{{ eta === undefined ? t('importYandexEstimating') : t('importYandexEta', { minutes: eta }) }}</span>
        <span>{{ t(yandex ? 'importYandexAddedCount' : 'importReadyCount', { ready, total: job.items.length }) }}</span>
        <span v-if="!yandex && preparingCount(job)">{{ t('importJobPreparingCount', { count: preparingCount(job) }) }}</span>
      </div>
      <div :class="$style.actions">
        <UiButton v-if="yandex && job.result && job.phase !== 'completed'" variant="primary" @click="openPlaylist">
          {{ t('importYandexOpenPlaylist') }}
        </UiButton>
        <UiButton v-if="job.phase === 'running' || job.phase === 'queued'" variant="soft" @click="manager.pause(job)">
          {{ t('importJobPause') }}
        </UiButton>
        <UiButton v-if="job.phase === 'paused' || job.phase === 'error'" :disabled="activeJobId === job.id" @click="manager.resume(job)">
          {{ t('importJobResume') }}
        </UiButton>
        <UiButton v-if="review && retryable" variant="ghost" @click="manager.resume(job, true)">
          {{ t('importJobRetry') }}
        </UiButton>
      </div>
      <p v-if="storageFailed" role="alert">
        {{ t('importJobStorageFailed') }}
      </p>
      <p v-if="report?.previously_applied" role="status">
        {{ t('importAlreadyApplied') }}
      </p>
      <template v-else-if="!yandex && job.phase !== 'completed' && report">
        <section :class="$style.section" aria-labelledby="import-review-heading">
          <div :class="$style.heading">
            <h3 id="import-review-heading">
              {{ t('importJobReviewHeading') }}
            </h3>
            <p>{{ t('importMissingHint') }}</p>
            <p v-if="editable && !review">
              {{ t('importJobChooseWhileSearching') }}
            </p>
          </div>
          <div :class="$style.actions">
            <UiButton v-for="option in filters" :key="option.key" :variant="filter === option.key ? 'primary' : 'ghost'" :aria-pressed="filter === option.key" @click="filter = option.key">
              {{ option.label }}
            </UiButton>
          </div>
          <ImportReviewRow
            v-for="entry in filtered.slice(0, limit)" :key="entry.item.line_id" :entry="entry"
            :active="activeJobId === job.id && activeLine === entry.item.line_id" :disabled="!editable"
            @choose="choose(entry.item.line_id, $event)" @skip="manager.select(job, entry.item.line_id, '')"
          />
          <p v-if="!filtered.length">
            {{ t('importJobNoItems') }}
          </p>
          <UiButton v-if="filtered.length > limit" variant="ghost" @click="limit += 25">
            {{ t('importJobShowMore') }}
          </UiButton>
        </section>
        <UiButton variant="primary" :disabled="!review || !ready || !title.trim() || storageFailed" @click="manager.apply(job)">
          {{ t('importConfirm') }}
        </UiButton>
      </template>
      <template v-if="job.result && yandex && job.phase === 'completed'">
        <p role="status">
          {{ t('importYandexAutomaticFinished', { imported: job.result.imported.length, missing, unavailable }) }}
        </p>
        <UiButton variant="primary" @click="openPlaylist">
          {{ t('importYandexOpenPlaylist') }}
        </UiButton>
        <UiButton v-if="job.phase === 'completed' && (missing || unavailable)" variant="ghost" @click="manager.retryYandex(job)">
          {{ t('importJobRetry') }}
        </UiButton>
      </template>
      <p v-else-if="job.result && !yandex" role="status">
        {{ t('importFinished', { imported: job.result.imported.length, unresolved: job.result.unresolved.length }) }}
      </p>
      <p v-if="job.result?.like_failed?.length" role="alert">
        {{ t('importLikesFailed', { count: job.result.like_failed.length }) }}
      </p>
      <p v-if="job.syncFailed" role="alert">
        {{ t('importSyncFailed') }}
      </p>
      <ImportDiagnosticsPanel :job="job" :directory="logDirectory" :log-failed="logFailed" />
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

</style>
