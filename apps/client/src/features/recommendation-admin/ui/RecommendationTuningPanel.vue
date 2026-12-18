<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { RecommendationTuning, RecommendationTuningChange } from '../../../shared/platform'
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { previewRecommendationTuning, readRecommendationTuning, saveRecommendationTuning } from '../../../shared/platform'
import { UiButton, UiDisclosure } from '../../../shared/ui'

const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const version = ref(0)
const draft = ref<RecommendationTuning>()
const validated = ref('')
const busy = ref(false)
const message = ref('')
const error = ref(false)
let pendingSave: { payload: string; requestId: string } | undefined
const policies = ['daily', 'thematic'] as const

function change(): RecommendationTuningChange | undefined {
  if (!draft.value) return undefined
  const config = draft.value
  const bounded = (value: unknown, min: number, max: number) =>
    typeof value === 'number' && Number.isInteger(value) && value >= min && value <= max
  if (!bounded(config.daily_tag_match_percent, 8, 16) || !policies.every(policy =>
    bounded(config[policy].novelty_percent, 75, 125)
    && bounded(config[policy].preference_percent, 75, 125))) return undefined
  return {
    version: version.value,
    config: { daily: { ...config.daily }, thematic: { ...config.thematic }, daily_tag_match_percent: config.daily_tag_match_percent },
  }
}

async function act(action: 'load' | 'check' | 'save' | 'reset') {
  if (busy.value) return
  const payload = action === 'reset' ? { version: version.value, reset: true } : change()
  if (action !== 'load' && !payload) {
    error.value = true
    message.value = t('recDiagnostics.invalid')
    return
  }
  busy.value = true
  error.value = false
  message.value = ''
  try {
    if (action === 'check' && payload) {
      await previewRecommendationTuning(payload)
      validated.value = JSON.stringify(payload)
      message.value = t('recDiagnostics.checked')
      return
    }
    if ((action === 'reset' || action === 'save') && payload) {
      const key = JSON.stringify(payload)
      const requestId = pendingSave?.payload === key ? pendingSave.requestId : crypto.randomUUID()
      pendingSave = { payload: key, requestId }
      await saveRecommendationTuning(payload, requestId)
      pendingSave = undefined
      message.value = t('recDiagnostics.saved')
    }
    const result = await readRecommendationTuning()
    version.value = result.version
    draft.value = result.config
    validated.value = ''
  } catch {
    error.value = true
    message.value = t('recDiagnostics.unavailable')
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <UiDisclosure :label="t('recDiagnostics.tuning')" compact>
    <div :class="$style.fields">
      <p>{{ t('recDiagnostics.futureOnly') }}</p>
      <UiButton v-if="!draft" :disabled="busy" @click="act('load')">
        {{ t('recDiagnostics.openTuning') }}
      </UiButton>
      <template v-else>
        <fieldset v-for="policy in policies" :key="policy" :class="$style.fields" :disabled="busy">
          <legend>{{ t(policy === 'daily' ? 'recManual.target.daily_mix' : 'recManual.target.thematic') }}</legend>
          <label>{{ t('recDiagnostics.novelty') }} <input v-model.number="draft[policy].novelty_percent" type="number" min="75" max="125" step="1"></label>
          <label>{{ t('recDiagnostics.preference') }} <input v-model.number="draft[policy].preference_percent" type="number" min="75" max="125" step="1"></label>
          <label v-if="policy === 'daily'">{{ t('recDiagnostics.tagMatch') }} <input v-model.number="draft.daily_tag_match_percent" type="number" min="8" max="16" step="1"></label>
        </fieldset>
        <div :class="$style.actions">
          <UiButton :disabled="busy || !change()" @click="act('check')">
            {{ t('recDiagnostics.check') }}
          </UiButton>
          <UiButton :disabled="busy || !change() || JSON.stringify(change()) !== validated" @click="act('save')">
            {{ t('recDiagnostics.save') }}
          </UiButton>
          <UiButton :disabled="busy" @click="act('reset')">
            {{ t('recDiagnostics.reset') }}
          </UiButton>
        </div>
      </template>
      <p v-if="message" :role="error ? 'alert' : 'status'">
        {{ message }}
      </p>
    </div>
  </UiDisclosure>
</template>

<style module>
.fields {
  display: grid;
  gap: var(--space-sm);
}

.fields label {
  display: grid;
  grid-template-columns: minmax(0, 18rem) 5.5rem;
  align-items: center;
  gap: var(--space-xs);
  overflow-wrap: anywhere;
}

fieldset.fields {
  min-inline-size: 0;
  margin: 0;
  padding: var(--space-sm);
  border: var(--border-width) solid var(--color-border);
  border-radius: var(--radius-control);
}

.fields input {
  inline-size: 5.5rem;
  min-block-size: var(--control-size-compact);
  padding-inline: var(--space-xs);
  border: var(--border-width) solid var(--color-border);
  border-radius: var(--radius-control);
  background: var(--color-surface);
  color: var(--color-text-primary);
}

.fields input:focus-visible {
  outline: 2px solid var(--color-focus);
  outline-offset: 2px;
}

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs);
}
</style>
