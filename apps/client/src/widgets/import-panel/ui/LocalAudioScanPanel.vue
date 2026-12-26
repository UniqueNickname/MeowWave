<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { LocalAudioDraft } from '../../../shared/platform'
import { FolderOpen, ListChecks, Music, Search } from '@lucide/vue'
import { computed, onMounted, useId } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiDisclosure, UiPanel, UiSwitch } from '../../../shared/ui'
import { useLocalAudioImport } from '../model/localAudioImportSession'

import LocalAudioBulkReview from './LocalAudioBulkReview.vue'
import LocalAudioImportQueue from './LocalAudioImportQueue.vue'
import LocalAudioMatchReviewer from './LocalAudioMatchReviewer.vue'

defineProps<{ canPropose?: boolean }>()
defineEmits<{ draft: [value: LocalAudioDraft] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { scan, matching: matchingState, automatic, queue: queueState, diagnostics, startCopy, autoBusy, selectionLocked, reviewOpen, manualMode, details } = useLocalAudioImport().getSession()
const { id, snapshot, issue, picking, stopping, working, loading, pick, cancel, previous, next, pageSize } = scan
const { matching, matches, completed, active, attempted, remaining, unavailable, offline, error: matchError, run, stop: stopMatching } = matchingState
const { job: queue, ready: queueReady, inFlight: importBusy } = queueState
const { path: diagnosticPath, failed: diagnosticFailed } = diagnostics
const { enabled, loading: configLoading, configError, loadConfig, phase, storage, start: startAutomatic, pause: pauseAutomatic } = automatic
// Refresh idle settings when returning from the AI settings page, without
// touching the configuration and consent of an active import.
onMounted(() => {
  if (id.value && !matching.value && !autoBusy.value && phase.value !== 'paused' && !configLoading.value)
    void loadConfig()
})
const storageId = useId()
const currentJob = computed(() => !!id.value && queue.value?.scan_id === id.value)
const readyMatches = computed(() => [...matches.values()].filter(match => match.state === 'unique' && match.candidates[0]?.kind === 'canonical').length)
function startReviewImport(revision: number, offerToStorage: boolean) {
  if (id.value) void startCopy({ id: id.value, revision, offer_to_storage: offerToStorage })
}
function duration(ms: number) {
  const seconds = Math.floor(ms / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}
</script>

<template>
  <UiPanel :class="$style.panel" aria-labelledby="local-audio-scan-heading">
    <header :class="$style.header">
      <h2 id="local-audio-scan-heading">
        {{ t('localAudioScan.title') }}
      </h2>
      <p v-if="!snapshot?.total && !queue">
        {{ t('localAudioScan.description') }}
      </p>
    </header>
    <p v-if="diagnosticPath" :class="[$style.note, $style['log-path']]">
      {{ t('localAudioFlow.scanLog') }}: {{ diagnosticPath }}
      <template v-if="diagnosticFailed">
        · {{ t('localAudioFlow.logFailed') }}
      </template>
    </p>
    <LocalAudioImportQueue
      :queue="queueState" :scan-id="id" :scan-total="snapshot?.total"
    />
    <LocalAudioBulkReview
      v-if="reviewOpen && id" :id="id" :matches="matches" :can-propose="canPropose"
      :import-busy="importBusy" :can-match="!!remaining" @match="reviewOpen = false; manualMode = true; run()" @import="startReviewImport"
      @back="reviewOpen = false" @draft="$emit('draft', $event)"
    />
    <div v-else :class="$style['scan-layout']">
      <div :class="$style['scan-controls']">
        <section v-if="snapshot?.end && snapshot.total && !currentJob" :class="$style['next-step']" aria-labelledby="local-audio-next-step">
          <template v-if="configLoading">
            <p role="status">
              {{ t('localAudioFlow.checkingSettings') }}
            </p>
          </template>
          <template v-else-if="enabled && !manualMode">
            <h3 id="local-audio-next-step">
              {{ t(matching || phase === 'analyzing' ? 'localAudioFlow.analyzing' : phase === 'preparing' ? 'localAudioFlow.preparing' : phase === 'paused' ? 'localAudioFlow.paused' : phase === 'noMatches' ? 'localAudioFlow.noMatches' : phase === 'error' ? 'localAudioFlow.error' : 'localAudioFlow.ready', { count: snapshot.total }) }}
            </h3>
            <p v-if="snapshot.end !== 'completed'" :class="$style.note">
              {{ t(`localAudioScan.status.${snapshot.end}`, { count: snapshot.total }) }}
            </p>
            <p v-if="matching || phase === 'analyzing' || phase === 'paused' || phase === 'preparing'" role="status" :class="$style.note">
              {{ t('localAudioMatch.reviewed', { count: completed, total: snapshot.total }) }}
              · {{ t('localAudioFlow.readyMatches', { count: readyMatches }) }}
            </p>
            <progress v-if="matching || autoBusy || phase === 'paused'" :value="completed" :max="snapshot.total" :aria-label="t('localAudioFlow.analyzing')" />
            <p v-if="phase === 'analyzing'" :class="$style.note">
              {{ t('localAudioFlow.backgroundAnalysis') }}
            </p>
            <p v-if="matching && active" :class="$style.note" role="status">
              {{ t(active.stage === 'artist' ? 'importYandexArtistProgress' : active.stage === 'track' ? 'importYandexTrackProgress' : 'importYandexPublishProgress', { artist: active.name, title: active.name }) }}
            </p>
            <p :class="$style.note">
              {{ t(phase === 'noMatches' ? 'localAudioFlow.noMatchesHint' : phase === 'error' ? 'localAudioFlow.errorHint' : autoBusy || phase === 'paused' ? 'localAudioFlow.notYet' : 'localAudioFlow.autoHint') }}
            </p>
            <div v-if="!matching && !autoBusy && phase !== 'paused'" :class="$style.actions">
              <UiSwitch :id="storageId" v-model="storage" :label="t('localAudioImport.offerStorage')" :disabled="importBusy" />
              <label :for="storageId">{{ t('localAudioImport.offerStorage') }}</label>
            </div>
            <div :class="$style.actions">
              <UiButton v-if="matching || phase === 'analyzing'" variant="soft" @click="pauseAutomatic">
                {{ t('localAudioImport.pause') }}
              </UiButton>
              <UiButton v-else-if="!matching && !autoBusy" variant="primary" :disabled="importBusy || !queueReady || configLoading" @click="startAutomatic">
                {{ t(phase === 'paused' ? 'localAudioImport.resume' : phase === 'noMatches' || phase === 'error' ? 'localAudioMatch.retry' : 'localAudioImport.start') }}
              </UiButton>
              <UiButton v-if="!matching && !autoBusy" variant="ghost" :disabled="importBusy" @click="reviewOpen = true">
                {{ t('localAudioFlow.manualReview') }}
              </UiButton>
            </div>
          </template>
          <template v-else>
            <h3 id="local-audio-next-step">
              {{ t(matching ? 'localAudioFlow.analyzing' : attempted ? 'localAudioFlow.matchingDone' : 'localAudioFlow.ready', { count: snapshot.total }) }}
            </h3>
            <p role="status" aria-atomic="true" :class="$style.note">
              {{ matching ? t('localAudioMatch.searching', { count: completed, total: snapshot.total })
                : attempted ? t('localAudioMatch.reviewed', { count: completed, total: snapshot.total })
                  : t(`localAudioScan.status.${snapshot.end}`, { count: snapshot.total }) }}
            </p>
            <progress v-if="matching" :value="completed" :max="snapshot.total" :aria-label="t('localAudioMatch.searching', { count: completed, total: snapshot.total })" />
            <p v-if="matching" :class="$style.note">
              {{ t('localAudioFlow.backgroundAnalysis') }}
            </p>
            <p v-if="matching && active" :class="$style.note" role="status">
              {{ t(active.stage === 'artist' ? 'importYandexArtistProgress' : active.stage === 'track' ? 'importYandexTrackProgress' : 'importYandexPublishProgress', { artist: active.name, title: active.name }) }}
            </p>
            <p :class="$style.note">
              {{ t('localAudioFlow.notYet') }}
            </p>
            <p v-if="configError" role="alert" :class="$style.note">
              {{ t('localAudioFlow.configError') }}
              <UiButton variant="ghost" @click="loadConfig">
                {{ t('localAudioFlow.queueRetry') }}
              </UiButton>
            </p>
            <p v-if="!matching && attempted" :class="$style.note">
              {{ t('localAudioFlow.manualHint') }}
            </p>
            <p v-if="!matching && (offline || unavailable)" :class="$style.note">
              {{ t(offline ? 'localAudioMatch.offlineHint' : 'localAudioMatch.unavailableHint') }}
            </p>
            <p v-if="matchError" role="alert" :class="$style.note">
              {{ t('localAudioMatch.error') }}
            </p>
            <div :class="$style.actions">
              <UiButton v-if="!matching && remaining" :variant="attempted ? 'soft' : 'primary'" :disabled="configLoading || importBusy" @click="run()">
                <Search :size="16" aria-hidden="true" />
                {{ t(!attempted ? 'localAudioMatch.start' : unavailable || offline || matchError ? 'localAudioMatch.retry' : 'localAudioMatch.continue') }}
              </UiButton>
              <UiButton v-if="matching" variant="ghost" @click="stopMatching">
                {{ t('localAudioMatch.stop') }}
              </UiButton>
              <UiButton v-else :variant="attempted ? 'primary' : 'soft'" :disabled="configLoading || importBusy" @click="reviewOpen = true">
                <ListChecks :size="16" aria-hidden="true" /> {{ t('localAudioReview.heading') }}
              </UiButton>
              <UiButton v-if="enabled && manualMode && !matching" variant="ghost" :disabled="importBusy" @click="manualMode = false">
                {{ t('localAudioFlow.switchAutomatic') }}
              </UiButton>
            </div>
          </template>
        </section>
        <p v-else-if="!currentJob && (picking || snapshot)" role="status" :class="$style.note">
          {{ picking ? t('localAudioScan.picking') : snapshot && t(`localAudioScan.status.${snapshot.end ?? 'active'}`, { count: snapshot.total }) }}
        </p>
        <p v-if="working" :class="$style.note">
          {{ t('localAudioFlow.backgroundAnalysis') }}
        </p>
        <p v-if="issue" role="alert" :class="$style.note">
          {{ t(`localAudioScan.error.${issue}`) }}
        </p>
        <div v-if="!autoBusy && !matching && !importBusy" :class="$style.actions">
          <UiButton type="button" :variant="snapshot?.total ? 'soft' : 'primary'" :disabled="selectionLocked" @click="pick('files')">
            <Music :size="18" aria-hidden="true" /> {{ t('localAudioScan.files') }}
          </UiButton>
          <UiButton type="button" variant="soft" :disabled="selectionLocked" @click="pick('folders')">
            <FolderOpen :size="18" aria-hidden="true" /> {{ t('localAudioScan.folders') }}
          </UiButton>
          <UiButton v-if="working" variant="ghost" :disabled="stopping" @click="cancel">
            {{ t('localAudioScan.stop') }}
          </UiButton>
        </div>
        <div v-if="currentJob && !importBusy && snapshot?.total && queue && queue.total < snapshot.total" :class="$style.actions">
          <UiButton variant="ghost" @click="reviewOpen = true">
            {{ t('localAudioFlow.manualReview') }}
          </UiButton>
        </div>
        <UiButton v-if="enabled && !manualMode && !autoBusy && snapshot?.items.length && !currentJob" variant="ghost" :aria-expanded="details" @click="details = !details">
          {{ t(details ? 'localAudioFlow.hideFiles' : 'localAudioFlow.showFiles') }}
        </UiButton>
      </div>
      <div :class="$style['scan-preview']">
        <ul v-if="snapshot?.items.length && !currentJob && (!enabled || manualMode || details)" :class="$style.rows">
          <li v-for="(row, index) in snapshot.items" :key="snapshot.offset + index" :class="$style.row">
            <div :class="$style.track">
              <Music :size="18" aria-hidden="true" />
              <div>
                <strong>{{ row.tags?.title || row.name }}</strong>
                <p v-if="row.tags?.artists.length || row.tags?.album">
                  {{ [...(row.tags.artists ?? []), row.tags.album].filter(Boolean).join(' · ') }}
                </p>
              </div>
              <span v-if="row.tags?.duration_ms">{{ duration(row.tags.duration_ms) }}</span>
            </div>
            <p v-if="row.issues.length" :class="$style.note">
              {{ row.issues.map(code => t(`localAudioScan.issue.${code}`)).join(' · ') }}
            </p>
            <LocalAudioMatchReviewer
              v-if="matches.has(snapshot.offset + index)"
              :match="matches.get(snapshot.offset + index)!" :row="row" :can-propose="canPropose" @draft="$emit('draft', $event)"
            />
            <UiDisclosure v-if="row.tags || row.sidecars.length" :key="`${id}:${snapshot.offset + index}`" compact :label="t('localAudioScan.details')">
              <dl :class="$style.details">
                <dt>{{ t('localAudioScan.fileName') }}</dt><dd>{{ row.name }}</dd>
                <template v-if="row.tags?.disc || row.tags?.track">
                  <dt>{{ t('localAudioScan.position') }}</dt><dd>{{ row.tags.disc ?? '—' }} / {{ row.tags.track ?? '—' }}</dd>
                </template>
                <template v-if="row.tags?.album_artists.length">
                  <dt>{{ t('localAudioScan.albumArtists') }}</dt><dd>{{ row.tags.album_artists.join(', ') }}</dd>
                </template>
                <template v-if="row.tags?.composers.length">
                  <dt>{{ t('localAudioScan.composers') }}</dt><dd>{{ row.tags.composers.join(', ') }}</dd>
                </template>
                <template v-if="row.tags?.mbid">
                  <dt>MusicBrainz ID</dt><dd>{{ row.tags.mbid }}</dd>
                </template>
                <template v-if="row.tags?.isrc">
                  <dt>ISRC</dt><dd>{{ row.tags.isrc }}</dd>
                </template>
                <template v-if="row.tags?.cover">
                  <dt>{{ t('localAudioScan.cover') }}</dt><dd>{{ t('localAudioScan.present') }}</dd>
                </template>
                <template v-if="row.sidecars.length">
                  <dt>{{ t('localAudioScan.lyrics') }}</dt><dd>{{ row.sidecars.map(x => `.${x.format}`).join(', ') }}</dd>
                </template>
              </dl>
            </UiDisclosure>
          </li>
        </ul>
        <div v-if="snapshot && snapshot.total > pageSize && !currentJob && (!enabled || manualMode || details)" :class="$style.actions">
          <UiButton type="button" variant="ghost" :disabled="!snapshot.offset || loading" @click="previous">
            {{ t('localAudioScan.previous') }}
          </UiButton>
          <UiButton type="button" variant="ghost" :disabled="snapshot.offset + pageSize >= snapshot.total || loading" @click="next">
            {{ t('localAudioScan.next') }}
          </UiButton>
        </div>
      </div>
    </div>
  </UiPanel>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.panel, .header, .rows, .row {
  display: grid;
  gap: var(--space-sm);
  min-inline-size: 0;
}

.header h2, .next-step h3, .header p, .row p, .note {
  margin: 0;
}

.header h2, .next-step h3 {
  @include type.text-heading(section);
}

.header p, .row p, .note, .details {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.next-step {
  display: grid;
  gap: var(--space-xs);
  padding: var(--space-sm);
  border: var(--border-width) solid var(--color-panel-border);
  border-radius: var(--radius-control);
}

.next-step progress {
  inline-size: 100%;
  accent-color: var(--color-accent);
}

.next-step .actions {
  margin-block-start: var(--space-xs);
}

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs);
}

.rows {
  margin: 0;
  padding: 0;
  list-style: none;
}

.row {
  border-block-start: var(--border-width) solid var(--color-border);
  padding-block-start: var(--space-sm);
  overflow-wrap: anywhere;
}

.track {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr) auto;
  gap: var(--space-xs);
  align-items: start;
}

.details {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr);
  gap: var(--space-xs) var(--space-md);
  margin: 0;
}

.details dd {
  margin: 0;
}

.log-path {
  overflow-wrap: anywhere;
  user-select: text;
}

.scan-layout, .scan-controls, .scan-preview {
  display: grid;
  align-content: start;
  gap: var(--space-md);
  min-inline-size: 0;
}

:global(:root[data-ambient-desktop]) .scan-layout:has(.rows) {
  grid-template-columns: minmax(0, 0.9fr) minmax(0, 1.1fr);
  align-items: start;
}

:global(:root[data-ambient-desktop]) .scan-preview:has(.rows) {
  border-inline-start: 1px solid var(--color-panel-border);
  padding-inline-start: var(--space-lg);
}

:global(:root[data-ambient-desktop]) .scan-controls > .actions {
  border: 1px dashed var(--color-panel-border);
  border-radius: var(--radius-control);
  padding: var(--space-md);
}

@container (max-width: 850px) {
  :global(:root[data-ambient-desktop]) .scan-layout:has(.rows) {
    grid-template-columns: minmax(0, 1fr);
  }

  :global(:root[data-ambient-desktop]) .scan-preview:has(.rows) {
    padding: 0;
    border: 0;
  }
}
</style>
