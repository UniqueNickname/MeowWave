<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { RecommendationDiagnosticsHistory } from '../../../shared/platform'
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { readRecommendationHistory } from '../../../shared/platform'
import { UiButton, UiDisclosure } from '../../../shared/ui'
import RecommendationTuningPanel from './RecommendationTuningPanel.vue'

const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const rows = ref<RecommendationDiagnosticsHistory['items']>([])
const revisions = ref<RecommendationDiagnosticsHistory['revisions']>([])
const cursor = ref<string | null>(null)
const busy = ref(false)
const error = ref(false)
const loaded = ref(false)
const show = ref(false)

async function load(next = false) {
  if (busy.value) return
  show.value = true
  busy.value = true
  error.value = false
  try {
    const page = await readRecommendationHistory(next ? cursor.value ?? undefined : undefined)
    rows.value = next ? [...rows.value, ...page.items] : page.items
    if (!next) revisions.value = page.revisions
    cursor.value = page.next_cursor
    loaded.value = true
  } catch {
    error.value = true
  } finally {
    busy.value = false
  }
}

function time(value: number | null) {
  return value === null ? t('recDiagnostics.unknown') : new Intl.DateTimeFormat(locale.value, {
    dateStyle: 'short', timeStyle: 'short',
  }).format(value)
}

function elapsed(value: number | null) {
  return value === null ? t('recDiagnostics.unknown') : t('recDiagnostics.seconds', {
    value: new Intl.NumberFormat(locale.value, { maximumFractionDigits: 2 }).format(value / 1000),
  })
}

function memory(bytes: number | null | undefined) {
  return bytes == null ? t('recDiagnostics.unknown') : t('recDiagnostics.mebibytes', {
    value: new Intl.NumberFormat(locale.value, { maximumFractionDigits: 1 }).format(bytes / 1_048_576),
  })
}

function name(kind: string) {
  const known = ['daily_mix', 'weekly_releases', 'thematic', 'acoustic', 'discovery', 'forgotten']
  return known.includes(kind) ? t(`recManual.target.${kind}`) : t('recDiagnostics.radio')
}
</script>

<template>
  <UiDisclosure :label="t('recDiagnostics.title')">
    <section :class="$style.content">
      <RecommendationTuningPanel />
      <h3>{{ t('recDiagnostics.history') }}</h3>
      <div :class="$style.actions">
        <UiButton :disabled="busy" @click="load()">
          {{ t(loaded ? 'recDiagnostics.refresh' : 'recDiagnostics.openHistory') }}
        </UiButton>
        <p v-if="busy" role="status">
          {{ t('recAdmin.loading') }}
        </p>
      </div>
      <p v-if="error" role="alert">
        {{ t('recDiagnostics.unavailable') }}
      </p>
      <p v-else-if="show && loaded && !rows.length">
        {{ t('recDiagnostics.empty') }}
      </p>
      <ul v-if="rows.length" :class="$style.rows">
        <li v-for="(row, index) in rows" :key="index" :class="$style.row">
          <strong>{{ name(row.kind) }}</strong>
          <span>{{ t(`recDiagnostics.outcome.${row.outcome}`) }} · {{ t('recDiagnostics.attempt', row) }}</span>
          <span>{{ t('recDiagnostics.started', { time: time(row.start_ms) }) }}</span>
          <UiDisclosure :label="t('recDiagnostics.timing')">
            <dl :class="$style.data">
              <dt>{{ t('recDiagnostics.scheduled') }}</dt><dd>{{ time(row.scheduled_ms) }}</dd>
              <dt>{{ t('recDiagnostics.queued') }}</dt><dd>{{ time(row.queued_ms) }}</dd>
              <dt>{{ t('recDiagnostics.finished') }}</dt><dd>{{ time(row.finish_ms) }}</dd>
              <dt>{{ t('recDiagnostics.wait') }}</dt><dd>{{ elapsed(row.queue_wait_ms) }}</dd>
              <dt>{{ t('recDiagnostics.wall') }}</dt><dd>{{ elapsed(row.wall_ms) }}</dd>
              <dt>{{ t('recDiagnostics.processCpu') }}</dt><dd>{{ elapsed(row.process_cpu_ms ?? null) }}</dd>
              <dt>{{ t('recDiagnostics.processMemory') }}</dt><dd>{{ memory(row.process_peak_rss_bytes) }}</dd>
              <template v-if="row.theme_summary">
                <dt>{{ t('recDiagnostics.themeSummary') }}</dt><dd>{{ row.theme_summary.published }} / {{ row.theme_summary.evaluated }}</dd>
                <template v-for="reason in ['insufficient_evidence', 'insufficient_after_diversity', 'overlap', 'theme_limit'] as const" :key="reason">
                  <dt>{{ t(`recDiagnostics.themeReason.${reason}`) }}</dt><dd>{{ row.theme_summary[reason] }}</dd>
                </template>
              </template>
            </dl>
            <p>{{ t('recDiagnostics.unmeasured') }}</p>
          </UiDisclosure>
        </li>
      </ul>
      <UiButton v-if="cursor" :disabled="busy" @click="load(true)">
        {{ t('recDiagnostics.more') }}
      </UiButton>
      <template v-if="revisions.length">
        <h3>{{ t('recDiagnostics.revisions') }}</h3>
        <UiDisclosure v-for="(snapshot, index) in revisions" :key="index" :label="`${name(snapshot.kind)} · ${time(snapshot.published_ms)}`">
          <dl :class="$style.data">
            <dt>{{ t('recDiagnostics.revision') }}</dt><dd>{{ snapshot.revision }}</dd>
            <dt>{{ t('recDiagnostics.retrieved') }}</dt><dd>{{ snapshot.counts?.retrieved ?? t('recDiagnostics.unknown') }}</dd>
            <dt>{{ t('recDiagnostics.eligible') }}</dt><dd>{{ snapshot.counts?.eligible ?? t('recDiagnostics.unknown') }}</dd>
            <dt>{{ t('recDiagnostics.selected') }}</dt><dd>{{ snapshot.counts?.selected ?? t('recDiagnostics.unknown') }}</dd>
            <template v-if="snapshot.counts?.rejections">
              <dt>{{ t('recDiagnostics.ineligible') }}</dt><dd>{{ snapshot.counts.rejections.failed_eligibility }}</dd>
              <dt>{{ t('recDiagnostics.notSelected') }}</dt><dd>{{ snapshot.counts.rejections.not_selected }}</dd>
            </template>
            <template v-if="snapshot.catalog">
              <dt>{{ t('recDiagnostics.catalog') }}</dt><dd>{{ t(`recDiagnostics.catalogStatus.${snapshot.catalog.status}`) }}</dd>
              <dt v-if="snapshot.catalog.generation">
                {{ t('recDiagnostics.datasetGeneration') }}
              </dt><dd v-if="snapshot.catalog.generation">
                {{ snapshot.catalog.generation }}
              </dd>
              <template v-if="snapshot.catalog.requested !== undefined">
                <dt>{{ t('recDiagnostics.verifiedLinks') }}</dt><dd>{{ snapshot.catalog.verified_links }} / {{ snapshot.catalog.requested }}</dd>
                <dt>{{ t('recDiagnostics.featureRows') }}</dt><dd>{{ snapshot.catalog.feature_rows }} / {{ snapshot.catalog.requested }}</dd>
              </template>
            </template>
            <template v-if="snapshot.embedding_coverage">
              <dt>{{ t('recDiagnostics.coverage') }}</dt>
              <dd>{{ snapshot.embedding_coverage.compatible }} / {{ snapshot.embedding_coverage.denominator }}</dd>
              <template v-for="model in snapshot.embedding_coverage.by_model" :key="`coverage/${model.model_id}/${model.version}`">
                <dt>{{ t('recDiagnostics.compatibleModel', { model: model.model_id, version: model.version }) }}</dt>
                <dd>{{ model.count }} / {{ snapshot.embedding_coverage.denominator }}</dd>
              </template>
            </template>
            <template v-if="snapshot.selected_scoring">
              <dt>{{ t('recDiagnostics.tags') }}</dt><dd>{{ snapshot.selected_scoring.tags }} / {{ snapshot.selected_scoring.denominator }}</dd>
              <dt>{{ t('recDiagnostics.metadata') }}</dt><dd>{{ snapshot.selected_scoring.metadata }} / {{ snapshot.selected_scoring.denominator }}</dd>
              <template v-for="model in snapshot.selected_scoring.embedding" :key="`${model.model_id}/${model.version}`">
                <dt>{{ model.model_id }} · {{ model.version }}</dt><dd>{{ model.count }} / {{ snapshot.selected_scoring.denominator }}</dd>
              </template>
            </template>
          </dl>
          <UiDisclosure v-if="snapshot.explanations?.length" :label="t('recDiagnostics.explain')">
            <dl v-for="sample in snapshot.explanations" :key="sample.position" :class="$style.data">
              <dt>{{ t('recDiagnostics.position') }}</dt><dd>{{ sample.position + 1 }}</dd>
              <template v-for="(value, key) in sample.terms" :key="key">
                <dt>{{ t(`recDiagnostics.term.${key}`) }}</dt><dd>{{ value?.toFixed(3) ?? t('recDiagnostics.unknown') }}</dd>
              </template>
            </dl>
          </UiDisclosure>
        </UiDisclosure>
      </template>
    </section>
  </UiDisclosure>
</template>

<style module>
.content, .rows, .row {
  display: grid;
  gap: var(--space-sm);
}

.rows {
  list-style: none;
  padding: 0;
  margin: 0;
}

.row {
  padding-block: var(--space-sm);
  border-block-end: 1px solid var(--color-border);
}

.actions {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: var(--space-xs);
}

.data {
  display: grid;
  grid-template-columns: minmax(0, 2fr) minmax(5ch, 1fr);
  gap: var(--space-xs);
}

.data dd {
  margin: 0;
  overflow-wrap: anywhere;
}
</style>
