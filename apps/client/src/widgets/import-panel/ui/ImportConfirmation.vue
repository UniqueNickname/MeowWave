<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { ImportConfirmResult, ImportItemInput, ImportPreviewResult, ImportSource } from '../../../shared/platform'
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { confirmImport, previewImport, updateLibrarySnapshot } from '../../../shared/platform'
import { UiButton, UiField, UiPanel, UiSelect, UiSwitch } from '../../../shared/ui'

const props = defineProps<{
  source: ImportSource
  items: ImportItemInput[]
  initialTitle: string
}>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const title = ref(props.initialTitle.slice(0, 200))
const busy = ref(false)
const failed = ref(false)
const syncFailed = ref(false)
const createMissing = ref(false)
const alsoLike = ref(false)
const report = ref<ImportPreviewResult | null>(null)
const result = ref<ImportConfirmResult | null>(null)
const selected = ref<Record<string, string>>({})
const operationId = ref('')
const playlistId = ref('')
let revision = 0

watch(() => [props.items, props.initialTitle, props.source], () => {
  revision++
  title.value = props.initialTitle.slice(0, 200)
  report.value = null
  result.value = null
  failed.value = false
  syncFailed.value = false
  createMissing.value = false
  alsoLike.value = false
  selected.value = {}
})
const statusKeys = {
  exact: 'importMatchExact',
  probable: 'importMatchProbable',
  unmatched: 'importMatchUnmatched',
  duplicate: 'importDuplicateTag',
  unavailable: 'importUnavailableLabel',
} as const

const canConfirm = computed(() => {
  const items = report.value?.preview.items ?? []
  return items.some(item => item.state === 'exact' || !!selected.value[item.line_id]
    || (createMissing.value && item.state === 'unmatched' && item.payload.title && item.payload.artists?.length))
})

async function prepare() {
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
    report.value = next
    selected.value = {}
    operationId.value = crypto.randomUUID()
    playlistId.value = crypto.randomUUID()
  }
  catch {
    if (generation === revision)
      failed.value = true
  }
  finally {
    busy.value = false
  }
}

async function apply() {
  if (busy.value || !report.value || !canConfirm.value || !title.value.trim())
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
      create_missing: createMissing.value,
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
    <UiButton v-if="!report" variant="primary" :disabled="busy || !items.length || items.length > 1000" @click="prepare">
      {{ t(busy ? 'importWorking' : 'importMatch') }}
    </UiButton>
    <template v-if="report">
      <p v-if="report.previously_applied" role="status">
        {{ t('importAlreadyApplied') }}
      </p>
      <template v-else-if="!result">
        <p>{{ t('importMatchSummary', report.preview.counts) }}</p>
        <div :class="$style.matches">
          <div v-for="item in report.preview.items" :key="item.line_id" :class="$style.match">
            <div>
              <strong>{{ item.payload.title }}</strong>
              <div>{{ item.payload.artists?.join(', ') }}</div>
            </div>
            <span>{{ t(statusKeys[item.state]) }}</span>
            <UiSelect
              v-if="item.candidates?.length" :id="`import-match-${item.line_id}`"
              :model-value="selected[item.line_id] ?? ''" :label="t('importChooseMatch')" :disabled="busy"
              :options="[{ value: '', label: t('importSkip') }, ...item.candidates.map(candidate => ({ value: candidate.id, label: `${candidate.title} — ${candidate.artists.map(artist => artist.name).join(', ')}` }))]"
              @update:model-value="selected[item.line_id] = $event"
            />
          </div>
        </div>
        <label>
          <input v-model="createMissing" type="checkbox" :disabled="busy">
          {{ t('importCreateMissing') }}
        </label>
        <UiButton variant="primary" :disabled="busy || !canConfirm || !title.trim()" @click="apply">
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

.heading h2, .heading p, .destination p {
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
  max-block-size: 30rem;
  overflow: auto;
}

.match {
  display: grid;
  gap: var(--space-xs);
  padding-block: var(--space-sm);
  border-block-end: 1px solid var(--color-panel-border);
}
</style>
