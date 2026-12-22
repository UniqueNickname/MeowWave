<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AudioReviewEdit, LocalAudioDraft } from '../../../shared/platform'
import type { AudioMatch } from '../model/localAudioMatching'
import type { AudioReviewFilter } from '../model/localAudioReview'
import { computed, ref, toRef, useId, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiDisclosure, UiField, UiModal, UiSelect, UiSwitch } from '../../../shared/ui'
import { albumReviewGroups } from '../model/localAudioAlbumReview'
import { audioReviewStates, canonicalAudioChoice, reviewState, validOrigin } from '../model/localAudioReview'
import { useLocalAudioReview } from '../model/useLocalAudioReview'
import LocalAudioAlbumChoices from './LocalAudioAlbumChoices.vue'
import LocalAudioReviewRow from './LocalAudioReviewRow.vue'

const props = defineProps<{ id: string; matches: ReadonlyMap<number, AudioMatch>; canPropose?: boolean; importBusy?: boolean; canMatch?: boolean }>()
defineEmits<{ back: []; match: []; draft: [value: LocalAudioDraft]; import: [revision: number, offerToStorage: boolean] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const base = useId()
const ready = ref(true)
const { draft, flags, groups, choices, rows, visible, filter, page, pages, loading, saving, issue, edit, load, readPage } =
  useLocalAudioReview(toRef(() => props.id), props.matches, ready)
const label = ref('')
const offerToStorage = ref(false)
const albumBusy = ref(false)
const editions = computed(() => draft.value ? albumReviewGroups(props.matches, flags.value, draft.value) : [])
watch(() => draft.value?.origin, origin => { label.value = origin ?? '' }, { immediate: true })
const options = computed(() => (['all', ...audioReviewStates] as AudioReviewFilter[]).map(value => ({
  value, label: t('localAudioReview.filterOption', { label: t(`localAudioReview.state.${value}`), count: groups.value?.[value].length ?? 0 }),
})))
const pending = ref<{ edit: AudioReviewEdit; count: number; scope: string }>()
const confirmed = computed(() => draft.value?.confirmed)
const exactChoices = computed(() => visible.value.flatMap(index => {
  const match = props.matches.get(index)
  const candidate = match?.state === 'unique' ? match.candidates[0] : undefined
  const choice = candidate && canonicalAudioChoice(candidate)
  if (!choice || flags.value[index] !== 'ready' || draft.value?.decisions[index]?.excluded || draft.value?.decisions[index]?.choice)
    return []
  return [{ index, choice }]
}))
const pageLabel = computed(() => t('localAudioReview.page', { page: page.value + 1, total: pages.value }))
function preview(group: 'exclude' | 'confirm' | 'accept') {
  if (!draft.value || confirmed.value || saving.value || albumBusy.value) return
  const scope = t(`localAudioReview.state.${filter.value}`)
  if (group === 'confirm') {
    if (!choices.value?.count || choices.value.repeated.size) return
    pending.value = { edit: { kind: 'confirm' }, count: choices.value.count, scope: t('localAudioReview.state.all') }
  } else if (group === 'accept') {
    if (!exactChoices.value.length) return
    pending.value = { edit: { kind: 'accept', choices: exactChoices.value }, count: exactChoices.value.length, scope }
  } else {
    const excluded = filter.value !== 'excluded'
    const indices = visible.value.filter(index => !!draft.value?.decisions[index]?.excluded !== excluded)
    if (!indices.length) return
    pending.value = { edit: { kind: 'exclude', indices, excluded }, count: indices.length, scope }
  }
}

async function applyPreview() {
  const change = pending.value
  if (change && await edit(change.edit)) pending.value = undefined
  else if (issue.value === 'conflict') pending.value = undefined
}
</script>

<template>
  <section :class="$style.review" :aria-labelledby="`${base}-heading`">
    <header :class="$style.header">
      <div>
        <h3 :id="`${base}-heading`">
          {{ t('localAudioReview.heading') }}
        </h3>
        <p>{{ t('localAudioReview.hint') }}</p>
      </div>
      <UiButton type="button" variant="ghost" :disabled="saving || albumBusy" @click="$emit('back')">
        {{ t('localAudioReview.back') }}
      </UiButton>
    </header>
    <div v-if="draft && !confirmed && canMatch" :class="$style.actions">
      <p>{{ t('localAudioReview.pendingHint') }}</p>
      <UiButton type="button" variant="soft" :disabled="saving || albumBusy" @click="$emit('match')">
        {{ t('localAudioReview.searchPending') }}
      </UiButton>
    </div>
    <p v-if="issue" role="alert">
      {{ t(`localAudioReview.error.${issue}`) }}
    </p>
    <UiButton v-if="issue === 'load' || issue === 'rows'" type="button" variant="soft" @click="issue === 'load' ? load() : readPage()">
      {{ t('localAudioReview.retry') }}
    </UiButton>
    <p v-if="!draft && !issue" role="status">
      {{ t('localAudioReview.loading') }}
    </p>
    <template v-if="draft">
      <div v-if="confirmed" :class="$style.box">
        <strong role="status">{{ t('localAudioReview.confirmed', { count: confirmed.length }) }}</strong>
        <p>{{ t('localAudioReview.preparedHint') }}</p>
        <div :class="$style.actions">
          <UiSwitch :id="`${base}-storage`" v-model="offerToStorage" :label="t('localAudioImport.offerStorage')" :disabled="saving || albumBusy || importBusy" />
          <label :for="`${base}-storage`">{{ t('localAudioImport.offerStorage') }}</label>
        </div>
        <UiButton type="button" variant="primary" :disabled="saving || albumBusy || importBusy" @click="$emit('import', draft.revision, offerToStorage)">
          {{ t('localAudioImport.start') }}
        </UiButton>
        <UiButton type="button" variant="soft" :disabled="saving || albumBusy || importBusy" @click="edit({ kind: 'reopen' })">
          {{ t('localAudioReview.reopen') }}
        </UiButton>
      </div>
      <UiDisclosure v-else compact :label="t('localAudioReview.batchOrigin')">
        <form :class="$style['origin-form']" @submit.prevent="edit({ kind: 'batch_origin', value: label })">
          <UiField :id="`${base}-origin`" v-model="label" :label="t('localAudioReview.batchOrigin')" :placeholder="t('localAudioReview.local')" :disabled="saving || albumBusy" autocomplete="off" />
          <p>{{ t('localAudioReview.originHint') }}</p>
          <div :class="$style.actions">
            <UiButton type="submit" variant="soft" :disabled="saving || albumBusy || !validOrigin(label) || label.trim() === (draft.origin ?? '')">
              {{ t('localAudioReview.saveOrigin') }}
            </UiButton>
            <UiButton type="button" variant="ghost" :disabled="saving || albumBusy || draft.origin === 'Monochrome'" @click="edit({ kind: 'batch_origin', value: 'Monochrome' })">
              Monochrome
            </UiButton>
            <UiButton v-if="draft.origin" type="button" variant="ghost" :disabled="saving || albumBusy" @click="edit({ kind: 'batch_origin', value: '' })">
              {{ t('localAudioReview.clearOrigin') }}
            </UiButton>
          </div>
          <p v-if="!validOrigin(label)" role="alert">
            {{ t('localAudioReview.invalidOrigin') }}
          </p>
        </form>
      </UiDisclosure>
      <LocalAudioAlbumChoices v-if="!confirmed" :groups="editions" :edit="edit" :disabled="saving" @busy="albumBusy = $event" />
      <div v-if="!confirmed" :class="$style.selection">
        <p aria-live="polite">
          {{ t('localAudioReview.selectedCount', { count: choices?.count ?? 0 }) }}
        </p>
        <UiButton type="button" variant="primary" :disabled="!choices?.count || !!choices.repeated.size || saving || albumBusy" @click="preview('confirm')">
          {{ t('localAudioReview.reviewSelection') }}
        </UiButton>
      </div>
      <p v-if="!confirmed && choices?.repeated.size" role="alert">
        {{ t('localAudioReview.repeated') }}
      </p>
      <div :class="$style.toolbar">
        <UiSelect :id="`${base}-filter`" v-model="filter" :label="t('localAudioReview.filter')" :options="options" :disabled="saving || albumBusy" />
        <div v-if="!confirmed" :class="$style.actions">
          <UiButton v-if="exactChoices.length" type="button" variant="soft" :disabled="saving || albumBusy" @click="preview('accept')">
            {{ t('localAudioReview.acceptExact') }}
          </UiButton>
          <UiButton v-if="visible.length" type="button" variant="ghost" :disabled="saving || albumBusy" @click="preview('exclude')">
            {{ t(filter === 'excluded' ? 'localAudioReview.restoreGroup' : 'localAudioReview.excludeGroup') }}
          </UiButton>
        </div>
      </div>
      <p v-if="loading" role="status">
        {{ t('localAudioReview.loading') }}
      </p>
      <p v-else-if="!visible.length" role="status">
        {{ t('localAudioReview.empty') }}
      </p>
      <ul v-else-if="rows.length" :class="$style.rows">
        <LocalAudioReviewRow
          v-for="{ index, row } in rows" :key="index" :row="row" :index="index"
          :state="reviewState(flags[index]!, matches.get(index), draft, index)" :match="matches.get(index)"
          :decision="draft.decisions[index]" :batch="draft.origin" :can-propose="canPropose"
          :locked="!!confirmed" :disabled="saving || albumBusy" :repeated="choices?.repeated.has(index)"
          @edit="edit" @draft="$emit('draft', $event)"
        />
      </ul>
      <nav v-if="pages > 1" :class="$style.actions" :aria-label="pageLabel">
        <UiButton type="button" variant="ghost" :disabled="!page || loading" @click="page--">
          {{ t('localAudioScan.previous') }}
        </UiButton>
        <span aria-live="polite">{{ pageLabel }}</span>
        <UiButton type="button" variant="ghost" :disabled="page + 1 >= pages || loading" @click="page++">
          {{ t('localAudioScan.next') }}
        </UiButton>
      </nav>
    </template>
    <UiModal v-if="pending" :dismissible="!saving" :aria-labelledby="`${base}-confirm`" @close="pending = undefined">
      <div :class="$style.confirm">
        <h3 :id="`${base}-confirm`">
          {{ t(`localAudioReview.preview.${pending.edit.kind === 'exclude' && !pending.edit.excluded ? 'restore' : pending.edit.kind}`, { count: pending.count }) }}
        </h3>
        <p>{{ t('localAudioReview.previewScope', { scope: pending.scope }) }}</p>
        <p>{{ t('localAudioReview.previewHint') }}</p>
        <p v-if="issue" role="alert">
          {{ t(`localAudioReview.error.${issue}`) }}
        </p>
        <div :class="$style.actions">
          <UiButton type="button" variant="ghost" :disabled="saving || albumBusy" @click="pending = undefined">
            {{ t('localAudioReview.cancel') }}
          </UiButton>
          <UiButton type="button" variant="primary" :disabled="saving || albumBusy" @click="applyPreview">
            {{ t('localAudioReview.confirm') }}
          </UiButton>
        </div>
      </div>
    </UiModal>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.review, .box, .origin-form, .confirm {
  display: grid;
  min-inline-size: 0;
  gap: var(--space-sm);
}

.review {
  padding-block-start: var(--space-sm);
  border-block-start: var(--border-width) solid var(--color-border);
}

.header, .toolbar, .actions, .selection {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-xs) var(--space-sm);
}

.header, .toolbar, .selection {
  justify-content: space-between;
}

.header h3, .confirm h3 {
  margin: 0;

  @include type.text-heading(section);
}

.review > p, .header p, .box p, .origin-form p, .selection p, .confirm p, .actions span {
  margin: 0;
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.box {
  padding: var(--space-sm);
  border: var(--border-width) solid var(--color-panel-border);
  border-radius: var(--radius-control);
}

.box button, .review > button {
  justify-self: start;
}

.rows {
  margin: 0;
  padding: 0;
  list-style: none;
}
</style>
