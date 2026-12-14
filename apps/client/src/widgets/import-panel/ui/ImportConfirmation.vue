<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { ImportConfirmResult, ImportItemInput, ImportPreviewResult, ImportSource } from '../../../shared/platform'
import type { BlockedProviders } from '../model/missingLookup'
import { computed, nextTick, onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { confirmImport, previewImport, readDownloads, updateLibrarySnapshot } from '../../../shared/platform'
import { UiButton, UiField, UiPanel, UiSwitch } from '../../../shared/ui'
import ImportCandidateCard from './ImportCandidateCard.vue'
import ImportMissingLookup from './ImportMissingLookup.vue'

const props = defineProps<{
  source: ImportSource
  items: ImportItemInput[]
  initialTitle: string
  sourceAlbums?: Record<string, string>
}>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const title = ref(props.initialTitle.slice(0, 200))
const busy = ref(false)
const lookupBusy = ref(false)
const batchBusy = ref(false)
const checked = ref(0)
const searchTotal = ref(0)
let searchRevision = 0
const missingLookups = ref<InstanceType<typeof ImportMissingLookup>[]>([])
const missingExpanded = ref(false)
const failed = ref(false)
const syncFailed = ref(false)
const alsoLike = ref(false)
const report = ref<ImportPreviewResult | null>(null)
const result = ref<ImportConfirmResult | null>(null)
const selected = ref<Record<string, string>>({})
const downloadedIds = ref(new Set<string>())
const operationId = ref('')
const playlistId = ref('')
let revision = 0
onScopeDispose(() => { revision++; searchRevision++ })

watch(() => [props.items, props.initialTitle, props.source], () => {
  revision++
  searchRevision++
  checked.value = 0
  searchTotal.value = 0
  title.value = props.initialTitle.slice(0, 200)
  report.value = null
  result.value = null
  failed.value = false
  syncFailed.value = false
  alsoLike.value = false
  selected.value = {}
  downloadedIds.value = new Set()
  missingExpanded.value = false
})
const reviewItems = computed(() => report.value?.preview.items.filter(item => item.state === 'probable') ?? [])
const missingItems = computed(() => report.value?.preview.items.filter(item => item.state === 'unmatched' || item.state === 'unavailable') ?? [])
const exactItems = computed(() => report.value?.preview.items.filter(item => item.state === 'exact') ?? [])
const selectedCount = computed(() => reviewItems.value.filter(item => !!selected.value[item.line_id]).length)
const canConfirm = computed(() => exactItems.value.length + selectedCount.value > 0)

function duration(ms?: number): string {
  if (ms === undefined || ms === null)
    return '—'
  const seconds = Math.floor(ms / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}

async function searchMissing() {
  if (busy.value || lookupBusy.value || batchBusy.value)
    return
  const generation = revision
  const run = ++searchRevision
  const current = () => generation === revision && run === searchRevision
  const blocked: BlockedProviders = new Set()
  missingExpanded.value = true
  batchBusy.value = true
  checked.value = 0
  try {
    await nextTick()
    const rows = missingLookups.value.filter(row => row.canAutoSearch())
    searchTotal.value = rows.length
    for (const row of rows) {
      if (!current()) break
      await row.lookup(blocked, current)
      if (current()) checked.value++
    }
  }
  finally {
    batchBusy.value = false
  }
}

function stopSearch() {
  searchRevision++
}

async function prepare(preserveChoices = false) {
  if (busy.value || !props.items.length || props.items.length > 1000)
    return
  const generation = revision
  busy.value = true
  failed.value = false
  result.value = null
  try {
    const next = await previewImport(props.source, props.items)
    if (generation !== revision)
      return
    const previous = selected.value
    report.value = next
    selected.value = preserveChoices ? Object.fromEntries(next.preview.items.flatMap(item => {
      const choice = previous[item.line_id]
      return choice && item.candidates?.some(candidate => candidate.id === choice) ? [[item.line_id, choice]] : []
    })) : {}
    operationId.value = crypto.randomUUID()
    playlistId.value = crypto.randomUUID()
    void readDownloads().then(items => {
      if (generation === revision)
        downloadedIds.value = new Set((items ?? []).map(item => item.recording_id))
    }).catch(() => undefined)
  }
  catch {
    if (generation === revision)
      failed.value = true
  }
  finally {
    busy.value = false
  }
  if (generation === revision && !report.value?.previously_applied && missingItems.value.length)
    void searchMissing()
}

async function apply() {
  if (busy.value || lookupBusy.value || batchBusy.value || !report.value || !canConfirm.value || !title.value.trim())
    return
  const generation = revision
  busy.value = true
  failed.value = false
  try {
    const next = await confirmImport({
      preview_id: report.value.preview.id,
      operation_id: operationId.value,
      playlist_id: playlistId.value,
      title: title.value.trim(),
      resolutions: Object.entries(selected.value).flatMap(([line_id, recording_id]) =>
        recording_id ? [{ line_id, recording_id }] : []),
      skip: [],
      also_like: alsoLike.value,
    })
    if (generation !== revision)
      return
    result.value = next
    try {
      await updateLibrarySnapshot(crypto.randomUUID())
    }
    catch {
      syncFailed.value = true
    }
  }
  catch {
    if (generation === revision)
      failed.value = true
  }
  finally {
    busy.value = false
  }
}
</script>

<template>
  <UiPanel :class="$style.section" aria-labelledby="import-destination-heading">
    <div :class="$style.heading">
      <h2 id="import-destination-heading">
        {{ t('importDestination') }}
      </h2>
      <p>{{ t('importDestinationDescription') }}</p>
    </div>
    <UiField id="import-confirm-title" v-model="title" :label="t('importPlaylistName')" :max-length="200" :disabled="busy || !!result" />
    <div v-if="!report?.previously_applied && !result" :class="$style.destination">
      <div>
        <label for="import-also-like">{{ t('importAlsoLike') }}</label>
        <p>{{ t(alsoLike ? 'importDestinationWithLikes' : 'importDestinationPlaylistOnly') }}</p>
      </div>
      <UiSwitch id="import-also-like" v-model="alsoLike" :label="t('importAlsoLike')" :disabled="busy" />
    </div>
    <p v-if="items.length > 1000" role="alert">
      {{ t('importServerLimit') }}
    </p>
    <UiButton v-if="!report" variant="primary" :disabled="busy || !items.length || items.length > 1000" @click="prepare()">
      {{ t(busy ? 'importWorking' : 'importMatch') }}
    </UiButton>
    <template v-if="report">
      <p v-if="report.previously_applied" role="status">
        {{ t('importAlreadyApplied') }}
      </p>
      <template v-else-if="!result">
        <div :class="$style.heading">
          <h3>{{ t('importReviewHeading') }}</h3>
          <p>{{ t('importMatchSummary', report.preview.counts) }}</p>
          <p>{{ t('importReviewHint') }}</p>
        </div>
        <div v-if="reviewItems.length" :class="$style.matches">
          <article v-for="item in reviewItems" :key="item.line_id" :class="$style.match">
            <div :class="$style.source">
              <span>{{ t('importSourceTrack') }}</span>
              <strong>{{ item.payload.title }}</strong>
              <span>{{ item.payload.artists?.join(', ') || '—' }}</span>
              <span>{{ t('importColumnAlbum') }}: {{ sourceAlbums?.[item.line_id] || t('importUnknownAlbum') }} · {{ duration(item.payload.duration_ms) }}</span>
            </div>
            <div :class="$style.heading">
              <h4>{{ t('importCatalogCandidates') }}</h4>
              <p>{{ t('importCandidateHint') }}</p>
            </div>
            <ImportCandidateCard
              v-for="candidate in item.candidates" :key="candidate.id" :candidate="candidate"
              :selected="selected[item.line_id] === candidate.id" :disabled="busy"
              :downloaded="downloadedIds.has(candidate.id)" :distinguish-id="(item.candidates?.length ?? 0) > 1"
              @choose="selected[item.line_id] = candidate.id"
            />
            <UiButton variant="ghost" :aria-pressed="!selected[item.line_id]" :disabled="busy" @click="selected[item.line_id] = ''">
              {{ t('importSkip') }}
            </UiButton>
          </article>
        </div>
        <details v-if="exactItems.length" :class="$style.details">
          <summary>{{ t('importExactList', { count: exactItems.length }) }}</summary>
          <ul>
            <li v-for="item in exactItems" :key="item.line_id">{{ item.payload.title }} — {{ item.payload.artists?.join(', ') }}</li>
          </ul>
        </details>
        <details v-if="missingItems.length" :open="missingExpanded" :class="$style.details" @toggle="missingExpanded = ($event.target as HTMLDetailsElement).open">
          <summary>{{ t('importMissingList', { count: missingItems.length }) }}</summary>
          <p>{{ t('importMissingHint') }}</p>
          <p v-if="searchTotal" role="status">{{ t('importLookupProgress', { checked, total: searchTotal }) }}</p>
          <UiButton v-if="batchBusy" variant="ghost" @click="stopSearch">
            {{ t('importStopLookup') }}
          </UiButton>
          <div :class="$style.matches">
            <ImportMissingLookup
              v-for="item in missingItems" :key="item.line_id" ref="missingLookups" :item="item" :album="sourceAlbums?.[item.line_id]"
              :disabled="busy || lookupBusy || batchBusy" @busy="lookupBusy = $event" @imported="prepare(true)"
            />
          </div>
        </details>
        <p role="status">{{ t('importReadyCount', { ready: exactItems.length + selectedCount, total: report.preview.items.length }) }}</p>
        <UiButton variant="primary" :disabled="busy || lookupBusy || batchBusy || !canConfirm || !title.trim()" @click="apply">
          {{ t(busy ? 'importWorking' : 'importConfirm') }}
        </UiButton>
      </template>
      <p v-if="result" role="status">
        {{ t('importFinished', { imported: result.imported.length, unresolved: result.unresolved.length }) }}
      </p>
      <p v-if="result?.like_failed?.length" role="alert">
        {{ t('importLikesFailed', { count: result.like_failed.length }) }}
      </p>
      <p v-if="syncFailed" role="alert">
        {{ t('importSyncFailed') }}
      </p>
    </template>
    <p v-if="failed" role="alert">
      {{ t('importRequestFailed') }}
    </p>
  </UiPanel>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.section {
  display: grid;
  gap: var(--space-md);
}

.heading {
  display: grid;
  gap: var(--space-xs);
}

.heading h2, .heading h3, .heading h4, .heading p, .destination p {
  margin: 0;
}

.heading p, .destination p {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.destination {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-md);
  padding: var(--space-md);
  border: var(--border-width) solid var(--color-panel-border);
  border-radius: var(--radius-control);
  background: var(--color-field);
}

.matches {
  display: grid;
  gap: var(--space-md);
}

.match {
  display: grid;
  gap: var(--space-sm);
  padding: var(--space-md);
  border: var(--border-width) solid var(--color-panel-border);
  border-radius: var(--radius-control);
}

.source {
  display: grid;
  gap: var(--space-xs);
  padding: var(--space-sm);
  border-radius: var(--radius-control);
  background: var(--color-field);
  overflow-wrap: anywhere;
}

.source > span {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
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
