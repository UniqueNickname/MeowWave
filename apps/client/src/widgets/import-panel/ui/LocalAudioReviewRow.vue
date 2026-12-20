<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AudioReviewDecision, AudioReviewEdit, LocalAudioDraft, ScanRow } from '../../../shared/platform'
import type { AudioMatch } from '../model/localAudioMatching'
import type { AudioReviewState } from '../model/localAudioReview'
import { Music } from '@lucide/vue'
import { computed, ref, useId, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiDisclosure, UiField } from '../../../shared/ui'
import { effectiveOrigin, validOrigin } from '../model/localAudioReview'
import LocalAudioCandidateList from './LocalAudioCandidateList.vue'

const props = defineProps<{ index: number; row: ScanRow; state: AudioReviewState; match?: AudioMatch; decision?: AudioReviewDecision;
  batch: string | null; disabled?: boolean; canPropose?: boolean; locked?: boolean; repeated?: boolean }>()
defineEmits<{ draft: [value: LocalAudioDraft]; edit: [value: AudioReviewEdit] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const field = useId()
const custom = ref('')
watch(() => props.decision?.origin, origin => { custom.value = origin?.kind === 'custom' ? origin.value : '' }, { immediate: true })
const origin = computed(() => effectiveOrigin(props.batch, props.decision?.origin))
const duration = computed(() => {
  if (!props.row.tags?.duration_ms) return '—'
  const seconds = Math.floor(props.row.tags.duration_ms / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
})
const rejected = computed(() => props.state === 'error' || props.state === 'duplicate' || !!props.decision?.excluded)
</script>

<template>
  <li :class="$style.row" :data-review-index="index">
    <div :class="$style.track">
      <Music :size="18" :class="$style.icon" aria-hidden="true" />
      <div :class="$style.copy">
        <strong>{{ row.tags?.title || row.name }}</strong>
        <span v-if="row.tags?.artists.length || row.tags?.album">
          {{ [...(row.tags?.artists ?? []), row.tags?.album].filter(Boolean).join(' · ') }}
        </span>
      </div>
      <span :class="$style.duration">{{ duration }}</span>
    </div>
    <div :class="$style.labels">
      <strong>{{ t(state === 'unknown' && match?.issue ? 'localAudioMatch.noMatchPartial' : `localAudioReview.state.${state}`) }}</strong>
      <span data-review-origin>{{ t('localAudioReview.originInline', { origin: origin ?? t('localAudioReview.local') }) }}</span>
    </div>
    <p v-if="decision?.choice">
      {{ t('localAudioReview.selected', { title: decision.choice.title }) }}
    </p>
    <p v-if="repeated && !decision?.excluded" role="status">
      {{ t('localAudioReview.repeated') }}
    </p>
    <p v-if="row.issues.length">
      {{ row.issues.map(issue => t(`localAudioScan.issue.${issue}`)).join(' · ') }}
    </p>
    <LocalAudioCandidateList
      v-if="!locked && !decision?.excluded && (state !== 'error')"
      :row="row" :match="match" :choice="decision?.choice" :can-propose="canPropose"
      :disabled="disabled || rejected" :rejected="rejected"
      @choose="$emit('edit', { kind: 'choose', index, choice: $event })" @draft="$emit('draft', $event)"
    />
    <div v-if="!locked" :class="$style.actions">
      <UiButton type="button" variant="ghost" :disabled="disabled" @click="$emit('edit', { kind: 'exclude', indices: [index], excluded: !decision?.excluded })">
        {{ t(decision?.excluded ? 'localAudioReview.restore' : 'localAudioReview.exclude') }}
      </UiButton>
    </div>
    <UiDisclosure v-if="!locked" compact :label="t('localAudioReview.rowOrigin')">
      <p>{{ row.name }}</p>
      <div :class="$style.actions">
        <UiButton
          type="button" :variant="!decision?.origin || decision.origin.kind === 'batch' ? 'primary' : 'soft'" :disabled="disabled"
          @click="$emit('edit', { kind: 'row_origin', index, origin: { kind: 'batch' } })"
        >
          {{ t('localAudioReview.useBatch') }}
        </UiButton>
        <UiButton
          type="button" :variant="decision?.origin.kind === 'local' ? 'primary' : 'soft'" :disabled="disabled"
          @click="$emit('edit', { kind: 'row_origin', index, origin: { kind: 'local' } })"
        >
          {{ t('localAudioReview.local') }}
        </UiButton>
      </div>
      <form :class="$style.fields" @submit.prevent="$emit('edit', { kind: 'row_origin', index, origin: { kind: 'custom', value: custom } })">
        <UiField :id="field" v-model="custom" :label="t('localAudioReview.custom')" :disabled="disabled" autocomplete="off" />
        <UiButton type="submit" variant="soft" :disabled="disabled || !validOrigin(custom) || !custom.trim()">
          {{ t('localAudioReview.saveOrigin') }}
        </UiButton>
      </form>
      <p v-if="!validOrigin(custom)" role="alert">
        {{ t('localAudioReview.invalidOrigin') }}
      </p>
    </UiDisclosure>
  </li>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.row, .copy, .fields {
  display: grid;
  min-inline-size: 0;
  gap: var(--space-xs);
}

.row {
  padding-block: var(--space-sm);
  border-block-start: var(--border-width) solid var(--color-border);
  overflow-wrap: anywhere;
}

.track {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr) auto;
  align-items: start;
  gap: var(--space-sm);
}

.icon, .duration, .copy > span, .row p, .labels span {
  color: var(--color-text-secondary);
}

.row p, .labels, .duration, .copy > span {
  margin: 0;

  @include type.text-style(secondary);
}

.labels, .actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs) var(--space-sm);
}

.fields button {
  justify-self: start;
}
</style>
