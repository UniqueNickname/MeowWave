<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { LocalAudioDraft, ScanRow  } from '../../../shared/platform'
import type { AudioMatch } from '../model/localAudioMatching'
import { useI18n } from 'vue-i18n'
import { UiDisclosure } from '../../../shared/ui'

import LocalAudioDraftPanel from './LocalAudioDraftPanel.vue'

defineProps<{ match: AudioMatch; row: ScanRow; canPropose?: boolean }>()
defineEmits<{ draft: [value: LocalAudioDraft] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
</script>

<template>
  <div :class="$style.result" :data-audio-match="match.state">
    <strong>{{ t(match.state === 'unknown' && match.issue ? 'localAudioMatch.noMatchPartial' : match.state === 'pending' && match.issue ? `localAudioMatch.issue.${match.issue}` : `localAudioMatch.state.${match.state}`) }}</strong>
    <UiDisclosure v-if="match.candidates.length" compact :label="t('localAudioMatch.candidates', { count: match.candidates.length })">
      <ul :class="$style.candidates">
        <li v-for="candidate in match.candidates" :key="`${candidate.kind}:${candidate.id}`">
          <span>{{ [candidate.title, candidate.artists.join(', '), candidate.album].filter(Boolean).join(' · ') }}</span>
          <small>{{ candidate.provider || t(`localAudioMatch.evidence.${candidate.evidence}`) }}</small>
        </li>
      </ul>
    </UiDisclosure>
    <LocalAudioDraftPanel v-if="canPropose && match.state === 'unknown' && !match.issue && row.tags" :row="row" @draft="$emit('draft', $event)" />
  </div>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.result, .candidates {
  display: grid;
  gap: var(--space-xs);
}

.result strong {
  @include type.text-style(secondary);
}

.result p, .result small {
  margin: 0;
  color: var(--color-text-secondary);

  @include type.text-style(compact);
}

.candidates {
  margin: 0;
  padding: 0;
  list-style: none;
}

.candidates li {
  display: grid;
  overflow-wrap: anywhere;
}

</style>
