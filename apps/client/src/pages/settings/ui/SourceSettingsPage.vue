<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AudioProviderId, MusicProvider, SourceAction, SourcePolicies, SourceSettingsRow, SourceSettingsSnapshot } from '../../../shared/platform'
import { Activity, ArrowLeft, Download, HardDrive, Headphones, Info, SlidersHorizontal } from '@lucide/vue'
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { nativePlaybackSources, probeMusicProvider, readMusicSources, saveMusicSources } from '../../../shared/platform'
import { UiButton, UiPanel, UiSelect, UiSkeleton } from '../../../shared/ui'
import { actions, choice, moveSource, orderedProviders } from '../model/musicSourceOrder'
import SourcePriorityList from './SourcePriorityList.vue'
import SourceProviderCard from './SourceProviderCard.vue'
import SourceStatisticsPanel from './SourceStatisticsPanel.vue'

const props = defineProps<{ canStorage?: boolean; active?: boolean }>()
defineEmits<{ openStorage: [] }>()

const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const snapshot = ref<SourceSettingsSnapshot>()
const initial = (): SourcePolicies => ({ playback: {}, download: {} })
const draft = ref<SourcePolicies>(initial())
const loading = ref(true)
const saving = ref(false)
const checking = ref<MusicProvider>()
const checkError = ref<{ source: MusicProvider; message: string }>()
const message = ref('')
const errorMessage = ref(false)
const diagnostics = ref(false)
const diagnosticsVisited = ref(false)
const selectedProvider = ref<AudioProviderId | ''>('')
const diagnosticsTitle = ref<HTMLElement>()
let generation = 0

const dirty = computed(() => snapshot.value !== undefined
  && JSON.stringify(draft.value) !== JSON.stringify(snapshot.value.policy))
const disabled = computed(() => saving.value || checking.value !== undefined)
const rows = computed(() => snapshot.value?.providers ?? [])
const providerOptions = computed(() => rows.value.map(row => ({
  value: row.definition.id, label: t(`sources.names.${row.definition.display_key}`),
})))
const selectedRow = computed(() => rows.value.find(row => row.definition.id === selectedProvider.value))
watch(rows, (value) => {
  if (!value.some(row => row.definition.id === selectedProvider.value)) {
    selectedProvider.value = value[0]?.definition.id ?? ''
  }
}, { immediate: true })

async function openDiagnostics() {
  diagnosticsVisited.value = true
  diagnostics.value = true
  await nextTick()
  diagnosticsTitle.value?.focus()
}

async function closeDiagnostics() {
  diagnostics.value = false
  await nextTick()
  // Return keyboard focus to the existing entry without reloading the draft.
  document.getElementById('open-source-diagnostics')?.focus()
}

const limited = computed(() => rows.value.flatMap(({ definition }) =>
  definition.source && !definition.default_automatic ? [definition.source] : [],
))
const orders = computed(() => ({
  playback: orderedProviders(rows.value, draft.value, 'playback'),
  download: orderedProviders(rows.value, draft.value, 'download'),
}))

// Refresh effective restrictions when returning from the global tab, without
// blocking local editing or replacing unsaved device choices.
const blocked = ref<Record<SourceAction, MusicProvider[]>>({ playback: [], download: [] })
watch([() => props.active, snapshot], ([active, value], _, onCleanup) => {
  blocked.value = { playback: [], download: [] }
  if (!active || !value || value.invalid_policy) return
  let canceled = false
  onCleanup(() => { canceled = true })
  for (const action of actions) {
    void nativePlaybackSources.readMusicSources(action).then((result) => {
      if (canceled) return
      blocked.value[action] = orders.value[action].filter(source => result.skipped?.[source] === 'central_disabled')
    }).catch(() => {})
  }
})

function priorityRows(action: SourceAction) {
  return orders.value[action].map(source => ({
    source,
    name: t(`sources.names.${source}`),
    enabled: choice(draft.value, source, action).enabled,
    note: blocked.value[action].includes(source) ? t('sources.blockedByServer')
      : limited.value.includes(source) ? t('sources.limitedLabel') : undefined,
  }))
}

function report(text: string, failed = false) {
  message.value = text
  errorMessage.value = failed
}

function messageFor(error: unknown) {
  if (error === 'SOURCE_SETTINGS_PROFILE') return t('sources.profileChanged')
  if (error === 'SOURCE_SETTINGS_COOLDOWN') return t('sources.cooldown')
  if (error === 'SOURCE_SETTINGS_DISABLED') return t('sources.checkDisabled')
  if (error === 'SOURCE_SETTINGS_UNSUPPORTED') return t('sources.unsupported')
  return t('sources.error')
}

function initialize(value: SourceSettingsSnapshot) {
  snapshot.value = value
  // No Vue proxies are passed to structuredClone.
  draft.value = {
    playback: { ...value.policy.playback },
    download: { ...value.policy.download },
  }
}

async function load() {
  const stamp = ++generation
  loading.value = true
  report('')
  try {
    const value = await readMusicSources()
    if (generation === stamp) initialize(value)
  }
  catch (error) {
    if (generation === stamp) report(messageFor(error), true)
  }
  finally {
    if (generation === stamp) loading.value = false
  }
}

function toggle(source: MusicProvider, action: SourceAction, enabled: boolean) {
  draft.value = { ...draft.value, [action]: {
    ...draft.value[action], [source]: { ...choice(draft.value, source, action), enabled },
  } }
  report('')
}

function move(source: MusicProvider, action: SourceAction, offset: number) {
  draft.value = moveSource(rows.value, draft.value, action, source, offset)
  report(t('sources.moved', { position: orders.value[action].indexOf(source) + 1 }))
}

async function save() {
  if (!snapshot.value || disabled.value || (!dirty.value && !snapshot.value.invalid_policy)) return
  const stamp = generation
  saving.value = true
  report('')
  try {
    const result = await saveMusicSources(snapshot.value.scope_token, draft.value)
    if (generation === stamp) {
      initialize(result)
      report(t('sources.saved'))
    }
  }
  catch (error) {
    if (generation === stamp) report(messageFor(error), true)
  }
  finally {
    if (generation === stamp) saving.value = false
  }
}

function canProbe(row: SourceSettingsRow) {
  const source = row.definition.source
  const policy = snapshot.value?.policy
  return source !== null && row.check_supported && !!policy && actions.some(action => choice(policy, source, action).enabled)
}

async function probe(row: SourceSettingsRow) {
  const source = row.definition.source
  if (!source || !snapshot.value || disabled.value || !canProbe(row)) return
  const stamp = generation
  checking.value = source
  checkError.value = undefined
  try {
    const result = await probeMusicProvider(snapshot.value.scope_token, source)
    if (generation === stamp) snapshot.value = result
  }
  catch (error) {
    if (generation === stamp) checkError.value = { source, message: messageFor(error) }
  }
  finally {
    if (generation === stamp) checking.value = undefined
  }
}

function observed(row: SourceSettingsRow) {
  return snapshot.value?.observed_domains.filter(domain => domain.provider === row.definition.id) ?? []
}

function reset() {
  draft.value = initial()
  report('')
}

onMounted(() => { void load() })
onBeforeUnmount(() => { generation++ })
</script>

<template>
  <div :class="$style.page" :aria-busy="loading || saving">
    <p :class="$style.intro">
      {{ t('sources.description') }}
    </p>
    <template v-if="loading">
      <UiSkeleton />
      <p role="status">
        {{ t('sources.loading') }}
      </p>
    </template>
    <template v-else-if="!snapshot">
      <p role="alert" :class="$style.notice">
        {{ message }}
      </p>
      <UiButton id="music-sources-retry" @click="load">
        {{ t('sources.retry') }}
      </UiButton>
    </template>
    <template v-else>
      <p v-if="snapshot.invalid_policy" role="alert" :class="$style.notice">
        {{ t('sources.invalid') }}
      </p>
      <section v-show="!diagnostics" :class="$style.section" aria-labelledby="source-priority-title">
        <header :class="$style.heading">
          <SlidersHorizontal :size="20" aria-hidden="true" />
          <div>
            <h2 id="source-priority-title">
              {{ t('sources.priorityTitle') }}
            </h2>
            <p>{{ t('sources.priorityHint') }}</p>
          </div>
          <UiButton id="open-source-diagnostics" variant="soft" :class="$style['diagnostics-link']" @click="openDiagnostics">
            <Activity :size="18" aria-hidden="true" /> {{ t('sources.openDiagnostics') }}
          </UiButton>
        </header>
        <div :class="$style['priority-layout']">
          <div :class="$style['priority-main']">
            <div :class="$style.grid">
              <SourcePriorityList
                v-for="action in actions" :key="action" prefix="source" :action="action"
                :label="t(`sources.actions.${action}`)" :rows="priorityRows(action)" :disabled="disabled"
                @toggle="(source, enabled) => toggle(source, action, enabled)"
                @move="(source, offset) => move(source, action, offset)"
              >
                <template #icon>
                  <component :is="action === 'playback' ? Headphones : Download" :size="18" aria-hidden="true" />
                </template>
              </SourcePriorityList>
            </div>
            <div :class="$style.savebar">
              <p :role="errorMessage ? 'alert' : 'status'" :class="{ [$style.error]: errorMessage }">
                {{ message || (dirty ? t('sources.unsaved') : t('sources.deviceScope')) }}
              </p>
              <div :class="$style.actions">
                <UiButton id="reset-music-sources" variant="ghost" :disabled="disabled" @click="reset">
                  {{ t('sources.defaults') }}
                </UiButton>
                <UiButton id="save-music-sources" variant="primary" :disabled="disabled || (!dirty && !snapshot.invalid_policy)" @click="save">
                  {{ t('sources.save') }}
                </UiButton>
              </div>
            </div>
          </div>
          <UiPanel :class="$style.tips">
            <h2><Info :size="18" aria-hidden="true" /> {{ t('sources.priorityTips') }}</h2>
            <p>{{ t('sources.reorderKeys') }}</p>
            <p>{{ t('sources.deviceScope') }}</p>
          </UiPanel>
        </div>
      </section>
      <section v-if="diagnosticsVisited" v-show="diagnostics" :class="$style.section" aria-labelledby="source-provider-title">
        <header :class="$style['diagnostics-heading']">
          <h2 id="source-provider-title" ref="diagnosticsTitle" tabindex="-1">
            {{ t('sources.providerTitle') }}
          </h2>
          <UiButton id="back-source-priority" variant="ghost" @click="closeDiagnostics">
            <ArrowLeft :size="18" aria-hidden="true" /> {{ t('sources.backToPriority') }}
          </UiButton>
        </header>
        <p v-if="rows.length === 0">
          {{ t('sources.empty') }}
        </p>
        <div v-else :class="$style['provider-select']">
          <span id="source-provider-label">{{ t('sources.selectProvider') }}</span>
          <UiSelect id="source-provider-select" v-model="selectedProvider" :label="t('sources.selectProvider')" :options="providerOptions" :disabled="disabled" />
        </div>
        <SourceProviderCard
          v-if="selectedRow" :key="selectedRow.definition.id" :row="selectedRow" :observations="observed(selectedRow)"
          :checking="checking !== undefined && checking === selectedRow.definition.source"
          :disabled="disabled" :can-check="canProbe(selectedRow)"
          :check-error="checkError && checkError.source === selectedRow.definition.source ? checkError.message : undefined"
          @check="probe(selectedRow)"
        />
        <SourceStatisticsPanel :scope-token="snapshot.scope_token" :can-storage="canStorage" />
      </section>
      <UiPanel v-if="canStorage" v-show="!diagnostics" :class="$style.storage">
        <HardDrive :size="20" aria-hidden="true" />
        <div>
          <h2>{{ t('settingsStorage') }}</h2>
          <p>{{ t('sources.storageSeparate') }}</p>
        </div>
        <UiButton id="source-settings-storage" variant="ghost" @click="$emit('openStorage')">
          {{ t('settingsStorage') }}
        </UiButton>
      </UiPanel>
    </template>
  </div>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.page,
.section {
  display: grid;
  gap: var(--space-md);
  min-inline-size: 0;
}

.page {
  gap: var(--space-lg);
}

.page :is(p, h2) {
  margin: 0;
}

.page h2 {
  @include type.text-style(section);
}

.intro,
.heading p,
.savebar p,
.storage p {
  color: var(--color-text-secondary);
}

.intro {
  max-inline-size: 68ch;
}

.heading,
.storage,
.diagnostics-heading {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-start;
  gap: var(--space-sm);
}

.heading > div,
.diagnostics-heading h2 {
  flex: 1 1 15rem;
}

.diagnostics-link {
  flex: none;
}

.priority-layout {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-start;
  gap: var(--space-md);
}

.priority-main {
  display: grid;
  flex: 1 1 48rem;
  min-inline-size: 0;
  max-inline-size: 58rem;
  gap: var(--space-md);
}

.tips {
  display: var(--sources-tips-display, grid);
  flex: 1 1 18rem;
  min-inline-size: 0;
  max-inline-size: 27rem;
  gap: var(--space-sm);
  color: var(--color-text-secondary);
}

.tips h2 {
  display: flex;
  align-items: center;
  gap: var(--space-xs);
  color: var(--color-text-primary);
}

.tips p {
  @include type.text-style(secondary);
}

.provider-select {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-sm);
}

.provider-select > div {
  flex: 1 1 16rem;
  max-inline-size: 30rem;
  min-inline-size: 0;
}

.heading svg,
.storage svg {
  flex: none;
  color: var(--color-accent);
}

.grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 18rem), 1fr));
  gap: var(--space-sm);
}

.savebar,
.actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-sm);
}

.savebar {
  justify-content: space-between;
}

.savebar p,
.storage p,
.heading p {
  @include type.text-style(secondary);
}

.savebar .error {
  color: var(--color-error);
}

.notice {
  padding: var(--space-sm);
  border-inline-start: 2px solid var(--color-warning);
  background: var(--color-surface);
}

.storage {
  flex-wrap: wrap;
}

.storage div {
  flex: 1 1 18rem;
}
</style>
