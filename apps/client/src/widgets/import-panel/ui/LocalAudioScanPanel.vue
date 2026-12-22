<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { LocalAudioDraft } from '../../../shared/platform'
import { FolderOpen, ListChecks, Music, Search } from '@lucide/vue'
import { ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiDisclosure, UiPanel } from '../../../shared/ui'
import { useLocalAudioMatching } from '../model/useLocalAudioMatching'
import { useLocalAudioScan } from '../model/useLocalAudioScan'

import LocalAudioBulkReview from './LocalAudioBulkReview.vue'
import LocalAudioImportQueue from './LocalAudioImportQueue.vue'
import LocalAudioMatchReviewer from './LocalAudioMatchReviewer.vue'

defineProps<{ canPropose?: boolean }>()
defineEmits<{ draft: [value: LocalAudioDraft] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { id, snapshot, issue, picking, stopping, working, loading, pick, cancel, previous, next, pageSize } = useLocalAudioScan()
const { matching, matches, completed, active, attempted, remaining, unavailable, offline, error: matchError, run, stop: stopMatching } = useLocalAudioMatching(id, snapshot)
const reviewOpen = ref(false)
const importStart = ref<{ id: string; revision: number; offer_to_storage: boolean }>()
const importBusy = ref(false)
watch(id, () => { reviewOpen.value = false })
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
      <p>{{ t('localAudioScan.description') }}</p>
    </header>
    <LocalAudioImportQueue :start="importStart" @busy="importBusy = $event" />
    <LocalAudioBulkReview
      v-if="reviewOpen && id" :id="id" :matches="matches" :can-propose="canPropose"
      :import-busy="importBusy" :can-match="!!remaining" @match="reviewOpen = false; run()" @import="(revision, offerToStorage) => { importStart = { id: id!, revision, offer_to_storage: offerToStorage } }"
      @back="reviewOpen = false" @draft="$emit('draft', $event)"
    />
    <template v-else>
      <div :class="$style.actions">
        <UiButton type="button" :variant="snapshot?.total ? 'soft' : 'primary'" :disabled="working || picking || matching" @click="pick('files')">
          <Music :size="18" aria-hidden="true" /> {{ t('localAudioScan.files') }}
        </UiButton>
        <UiButton type="button" variant="soft" :disabled="working || picking || matching" @click="pick('folders')">
          <FolderOpen :size="18" aria-hidden="true" /> {{ t('localAudioScan.folders') }}
        </UiButton>
        <UiButton v-if="working" variant="ghost" :disabled="stopping" @click="cancel">
          {{ t('localAudioScan.stop') }}
        </UiButton>
      </div>
      <section v-if="snapshot?.end && snapshot.total" :class="$style['next-step']" aria-labelledby="local-audio-next-step">
        <h3 id="local-audio-next-step">
          {{ t('localAudioScan.nextStep') }}
        </h3>
        <p role="status" aria-atomic="true" :class="$style.note">
          {{ matching
            ? t('localAudioMatch.searching', { count: completed, total: snapshot.total })
            : attempted
              ? t('localAudioMatch.reviewed', { count: completed, total: snapshot.total })
              : t(`localAudioScan.status.${snapshot.end}`, { count: snapshot.total }) }}
        </p>
        <progress v-if="matching" :value="completed" :max="snapshot.total" :aria-label="t('localAudioMatch.searching', { count: completed, total: snapshot.total })" />
        <p v-if="matching && active" :class="$style.note" role="status">
          {{ t(active.stage === 'artist' ? 'importYandexArtistProgress' : active.stage === 'track' ? 'importYandexTrackProgress' : 'importYandexPublishProgress', { artist: active.name, title: active.name }) }}
        </p>
        <p v-if="!matching && !attempted" :class="$style.note">
          {{ t('localAudioScan.catalogHint') }}
        </p>
        <p v-if="!matching && (offline || unavailable)" :class="$style.note">
          {{ t(offline ? 'localAudioMatch.offlineHint' : 'localAudioMatch.unavailableHint') }}
        </p>
        <p v-if="matchError" role="alert" :class="$style.note">
          {{ t('localAudioMatch.error') }}
        </p>
        <div :class="$style.actions">
          <UiButton v-if="!matching && remaining" variant="primary" @click="run">
            <Search :size="16" aria-hidden="true" />
            {{ t(!attempted ? 'localAudioMatch.start' : unavailable || offline || matchError ? 'localAudioMatch.retry' : 'localAudioMatch.continue') }}
          </UiButton>
          <UiButton v-if="matching" variant="ghost" @click="stopMatching">
            {{ t('localAudioMatch.stop') }}
          </UiButton>
          <UiButton v-else :variant="remaining ? 'soft' : 'primary'" @click="reviewOpen = true">
            <ListChecks :size="16" aria-hidden="true" /> {{ t('localAudioReview.heading') }}
          </UiButton>
        </div>
      </section>
      <p v-else-if="picking || snapshot" role="status" :class="$style.note">
        {{ picking ? t('localAudioScan.picking') : snapshot && t(`localAudioScan.status.${snapshot.end ?? 'active'}`, { count: snapshot.total }) }}
      </p>
      <p v-if="issue" role="alert" :class="$style.note">
        {{ t(`localAudioScan.error.${issue}`) }}
      </p>
      <ul v-if="snapshot?.items.length" :class="$style.rows">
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
      <div v-if="snapshot && snapshot.total > pageSize" :class="$style.actions">
        <UiButton type="button" variant="ghost" :disabled="!snapshot.offset || loading" @click="previous">
          {{ t('localAudioScan.previous') }}
        </UiButton>
        <UiButton type="button" variant="ghost" :disabled="snapshot.offset + pageSize >= snapshot.total || loading" @click="next">
          {{ t('localAudioScan.next') }}
        </UiButton>
      </div>
    </template>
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
</style>
