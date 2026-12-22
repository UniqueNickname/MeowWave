<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton } from '../../../shared/ui'
import CentralSourceSettingsPage from './CentralSourceSettingsPage.vue'
import SourceSettingsPage from './SourceSettingsPage.vue'

type Scope = 'device' | 'global'

const props = defineProps<{ canDevice: boolean; canGlobal: boolean; canStorage: boolean; scope: Scope }>()
const emit = defineEmits<{ selectScope: [scope: Scope]; openStorage: []; expired: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const desktop = document.documentElement.hasAttribute('data-ambient-desktop')
const blocked = ref(false)
const globalAvailable = computed(() => props.canGlobal && !blocked.value)
const scopes = computed<Scope[]>(() => [
  ...(props.canDevice ? ['device' as const] : []),
  ...(globalAvailable.value ? ['global' as const] : []),
])
const active = computed(() => scopes.value.includes(props.scope) ? props.scope : scopes.value[0])
const visited = ref(new Set<Scope>())
watch(active, (scope) => {
  if (scope) visited.value.add(scope)
}, { immediate: true })
watch(() => props.canGlobal, (allowed) => {
  if (allowed) blocked.value = false
})

function navigateTabs(event: KeyboardEvent) {
  if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key) || !active.value || scopes.value.length < 2) return
  event.preventDefault()
  const items = scopes.value
  const index = event.key === 'Home' ? 0 : event.key === 'End' ? items.length - 1
    : (items.indexOf(active.value) + (event.key === 'ArrowLeft' ? -1 : 1) + items.length) % items.length
  const next = items[index]
  if (!next) return
  emit('selectScope', next)
  document.getElementById(`sources-${next}-tab`)?.focus()
}

function expire() {
  blocked.value = true
  if (props.canDevice) emit('selectScope', 'device')
  document.getElementById('workspace-heading')?.focus()
  emit('expired')
}
</script>

<template>
  <div :class="$style.page">
    <Teleport to="#source-scope-tabs" :disabled="!desktop" defer>
      <div v-if="scopes.length > 1" data-source-scope :class="$style.tabs" role="tablist" :aria-label="t('sources.title')" @keydown="navigateTabs">
        <UiButton
          v-for="item in scopes" :id="`sources-${item}-tab`" :key="item" role="tab" :aria-controls="`sources-${item}-panel`"
          :aria-selected="active === item" :tabindex="active === item ? 0 : -1"
          :class="$style.tab" :variant="active === item ? 'primary' : 'soft'" @click="emit('selectScope', item)"
        >
          {{ t(item === 'device' ? 'sources.deviceTab' : 'sources.globalTab') }}
        </UiButton>
      </div>
    </Teleport>
    <div
      v-if="canDevice" v-show="active === 'device'" id="sources-device-panel"
      :role="scopes.length > 1 ? 'tabpanel' : undefined" :aria-labelledby="scopes.length > 1 ? 'sources-device-tab' : undefined"
    >
      <SourceSettingsPage v-if="visited.has('device')" :active="active === 'device'" :can-storage="canStorage" @open-storage="emit('openStorage')" />
    </div>
    <div
      v-if="globalAvailable" v-show="active === 'global'" id="sources-global-panel"
      :role="scopes.length > 1 ? 'tabpanel' : undefined" :aria-labelledby="scopes.length > 1 ? 'sources-global-tab' : undefined"
    >
      <CentralSourceSettingsPage v-if="visited.has('global')" @expired="expire" />
    </div>
    <p v-if="blocked" :class="$style.notice" role="alert">
      {{ t('centralSources.denied') }}
    </p>
  </div>
</template>

<style module lang="scss">
.page {
  display: grid;
  gap: var(--space-lg);
  min-inline-size: 0;
}

.tabs {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, max-content));
  gap: var(--space-sm);
}

.tabs .tab {
  min-inline-size: 0;
  border-radius: var(--radius-control);
}

.notice {
  margin: 0;
  color: var(--color-error);
}

@media (width > 46rem) {
  :global(:root[data-ambient-desktop]) .tabs {
    grid-template-columns: minmax(0, 206px) minmax(0, 144px);
    gap: 8px;
    padding: 7px;
    border: 1px solid var(--glass-border);
    border-radius: 29px;
    background: var(--ag-account-fill);
  }

  :global(:root[data-ambient-desktop]) .tabs .tab {
    min-block-size: 42px;
    border-radius: 21px;
    white-space: nowrap;
  }
}
</style>
