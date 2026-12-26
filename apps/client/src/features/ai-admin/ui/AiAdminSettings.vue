<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AiConnectionCheck, AiSettings, AiSettingsChange } from '../../../shared/platform'
import type { Draft } from '../model/form'
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { checkAiConnection, readAiSettings, requiresProfileRefresh, saveAiSettings } from '../../../shared/platform'
import { UiButton, UiField, UiModal, UiPanel, UiSwitch } from '../../../shared/ui'
import { changeFromDraft, checkConfig, emptyDraft, toDraft } from '../model/form'

const emit = defineEmits<{ expired: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const source = ref<AiSettings>()
const draft = ref<Draft>(emptyDraft())
const busy = ref(false)
const checking = ref(false)
const check = ref<AiConnectionCheck>()
const confirmReset = ref(false)
const saved = ref(false)
const error = ref<'offline' | 'conflict' | 'denied' | 'invalid' | 'error' | 'refreshFailed'>()
const proposed = computed(() => source.value && draft.value && changeFromDraft(draft.value, source.value.version))
const dirty = computed(() => source.value && draft.value && JSON.stringify(draft.value) !== JSON.stringify(toDraft(source.value)))
let alive = true
let pending: { fingerprint: string; id: string } | undefined
onBeforeUnmount(() => { alive = false })
onMounted(load)

function handle(reason: unknown, writing: boolean) {
  const code = String(reason)
  if (requiresProfileRefresh(reason) || code.includes('AUTH_FORBIDDEN')) {
    source.value = undefined
    draft.value = emptyDraft()
    error.value = 'denied'
    emit('expired')
  } else if (code.includes('SYNC_CONFLICT')) {
    error.value = 'conflict'
  } else if (writing && code.includes('VALIDATION')) {
    error.value = 'invalid'
  } else {
    error.value = code.includes('SERVER_UNREACHABLE') ? 'offline' : 'error'
  }
}

async function load() {
  busy.value = true
  error.value = undefined
  saved.value = false
  check.value = undefined
  try {
    const response = await readAiSettings()
    if (!alive) return
    source.value = response
    draft.value = toDraft(response)
    pending = undefined
  } catch (reason) {
    if (alive) handle(reason, false)
  } finally {
    if (alive) busy.value = false
  }
}

async function submit(change: AiSettingsChange | undefined) {
  if (!change || busy.value) return
  check.value = undefined
  confirmReset.value = false
  busy.value = true
  saved.value = false
  error.value = undefined
  const fingerprint = JSON.stringify(change)
  if (pending?.fingerprint !== fingerprint) pending = { fingerprint, id: crypto.randomUUID() }
  try {
    await saveAiSettings(change, pending.id)
  } catch (reason) {
    if (alive) {
      handle(reason, true)
      busy.value = false
    }
    return
  }
  if (!alive) return
  pending = undefined
  try {
    const response = await readAiSettings()
    if (!alive) return
    source.value = response
    draft.value = toDraft(response)
    saved.value = true
  } catch {
    if (!alive) return
    source.value = undefined
    draft.value = emptyDraft()
    error.value = 'refreshFailed'
  } finally {
    if (alive) busy.value = false
  }
}

function edit<K extends keyof Draft>(key: K, value: Draft[K]) {
  if (key === 'base_url' && value !== draft.value.base_url && draft.value.api_key.startsWith('•'))
    draft.value.api_key = ''
  draft.value[key] = value
  check.value = undefined
}

async function runCheck() {
  if (!draft.value || checking.value) return
  const config = checkConfig(draft.value)
  if (!config) {
    error.value = 'invalid'
    return
  }
  checking.value = true
  check.value = undefined
  error.value = undefined
  try {
    const response = await checkAiConnection(config)
    if (alive && JSON.stringify(config) === JSON.stringify(checkConfig(draft.value))) check.value = response
  } catch (reason) {
    if (alive) handle(reason, false)
  } finally {
    if (alive) checking.value = false
  }
}
</script>

<template>
  <section :class="$style.page" :aria-label="t('aiAdmin.title')" :aria-busy="busy">
    <p v-if="error" role="alert" :class="$style.error">
      {{ t(`aiAdmin.${error}`) }}
    </p>
    <template v-if="source">
      <form :class="$style.form" @submit.prevent="submit(proposed || undefined)">
        <div :class="$style.columns">
          <UiPanel :class="[$style.options, $style.assistant]">
            <div :class="$style['option-row']">
              <div>
                <label for="ai-enabled">{{ t('aiAdmin.enabled') }}</label>
                <p>{{ t('aiAdmin.enabledHelp') }}</p>
              </div>
              <UiSwitch id="ai-enabled" v-model="draft.enabled" :label="t('aiAdmin.enabled')" :disabled="busy" />
            </div>
            <p :class="$style.lead">
              {{ t('aiAdmin.description') }}
            </p>
          </UiPanel>
          <UiPanel :class="$style.options">
            <div :class="$style.fields">
              <UiField
                id="ai-base-url" :model-value="draft.base_url" type="url" :label="t('aiAdmin.baseUrl')" placeholder="https://api.openai.com/v1"
                :max-length="2048" :disabled="busy" @update:model-value="edit('base_url', $event)"
              />
              <p>{{ t('aiAdmin.baseUrlHelp') }}</p>
              <UiField
                id="ai-api-key" :model-value="draft.api_key" type="password" :label="t('aiAdmin.apiKey')" :max-length="512" :disabled="busy"
                reveal-label="AI" conceal-label="AI" @update:model-value="edit('api_key', $event)"
              />
              <p>{{ t('aiAdmin.apiKeyHelp') }}</p>
              <UiField
                id="ai-model" :model-value="draft.model" :label="t('aiAdmin.model')" :max-length="128" :disabled="busy"
                @update:model-value="edit('model', $event)"
              />
            </div>
            <div :class="$style.actions">
              <UiButton id="ai-check" :disabled="busy || checking || !proposed || !draft.model.trim()" @click="runCheck">
                {{ checking ? t('aiAdmin.checking') : t('aiAdmin.check') }}
              </UiButton>
              <span v-if="check?.ok" role="status">{{ t('aiAdmin.checkOk', { ms: check.latency_ms }) }}</span>
              <span v-else-if="check && !check.ok" role="alert" :class="$style.error">{{ t('aiAdmin.checkFailed', { reason: check.reason }) }}</span>
            </div>
          </UiPanel>
        </div>
        <div :class="[$style.actions, $style['save-bar']]">
          <UiButton id="ai-save" type="submit" variant="primary" :disabled="busy || checking || !dirty || !proposed || error === 'conflict'">
            {{ busy ? t('aiAdmin.saving') : t('aiAdmin.save') }}
          </UiButton>
          <UiButton :disabled="busy || checking || error === 'conflict'" @click="confirmReset = true">
            {{ t('aiAdmin.reset') }}
          </UiButton>
          <UiButton v-if="error === 'conflict'" id="ai-reload" @click="load">
            {{ t('aiAdmin.reload') }}
          </UiButton>
          <span v-if="saved && !dirty" role="status">{{ t('aiAdmin.saved') }}</span>
          <span v-else-if="dirty && !proposed" role="status">{{ t('aiAdmin.invalid') }}</span>
        </div>
      </form>
      <UiModal v-if="confirmReset" :aria-label="t('aiAdmin.reset')" @close="confirmReset = false">
        <h2>{{ t('aiAdmin.reset') }}</h2>
        <p>{{ t('aiAdmin.resetBody') }}</p>
        <div :class="$style.actions">
          <UiButton autofocus @click="confirmReset = false">
            {{ t('aiAdmin.cancel') }}
          </UiButton>
          <UiButton @click="submit({ action: 'reset', version: source.version })">
            {{ t('aiAdmin.resetConfirm') }}
          </UiButton>
        </div>
      </UiModal>
    </template>
    <UiPanel v-else>
      <p v-if="busy" role="status">
        {{ t('aiAdmin.loading') }}
      </p>
      <UiButton v-else-if="error !== 'denied'" @click="load">
        {{ t('aiAdmin.reload') }}
      </UiButton>
    </UiPanel>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.page, .form, .fields, .options {
  display: grid;
  min-inline-size: 0;
}

.page, .form {
  gap: var(--space-sm);
}

.page {
  max-inline-size: 40rem;
}

.form {
  gap: var(--space-lg);
}

.fields {
  gap: var(--space-xs);
}

.options {
  gap: var(--space-md);
  border: var(--border-width) solid var(--color-border);
  border-radius: var(--radius-panel);
  background: var(--color-surface);
  padding: var(--space-md);
}

.page :is(h2, p) {
  margin: 0;
}

.option-row label {
  @include type.text-style(body);
  @include type.text-weight(semibold);
}

.lead, .fields p {
  color: var(--color-text-secondary);
}

.fields p {
  @include type.text-style(secondary);
}

.error {
  color: var(--color-error);
}

.actions, .option-row {
  display: flex;
  align-items: center;
  gap: var(--space-sm);
}

.actions {
  flex-wrap: wrap;
}

.option-row {
  justify-content: space-between;
  padding-block-end: var(--space-sm);
  border-block-end: var(--border-width) solid var(--color-border);
}

.option-row > div {
  min-inline-size: 0;
}

.save-bar {
  position: sticky;
  z-index: 1;
  inset-block-start: 0;
  padding-block: var(--space-xs);
  border-block-end: var(--border-width) solid var(--color-border);
  background: var(--workspace-surface, var(--color-surface));
}

:global(:root[data-ambient-desktop]) .page {
  max-inline-size: none;
}

.columns {
  display: grid;
  gap: var(--space-md);
}

:global(:root[data-ambient-desktop]) .columns {
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 22rem), 1fr));
  align-items: start;
  gap: 48px;
}

:global(:root[data-ambient-desktop]) .options {
  background: transparent;
  border: 0;
  padding: 0;
}

:global(:root[data-ambient-desktop]) .assistant {
  padding: var(--space-lg);
  border-radius: var(--radius-panel);
  border: 1px solid var(--color-panel-border);
  background: var(--color-elevated);
}

:global(:root[data-ambient-desktop]) .save-bar {
  position: static;
  justify-content: flex-start;
  flex-direction: row-reverse;
  border-block-end: 0;
  border-block-start: 1px solid var(--color-panel-border);
  background: transparent;
  padding-block-start: var(--space-lg);
}
</style>