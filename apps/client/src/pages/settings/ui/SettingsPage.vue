<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { ChevronRight, HardDrive, RadioTower, Settings2, SlidersHorizontal, Sparkles, Upload, UserRound } from '@lucide/vue'
import { useI18n } from 'vue-i18n'
import { UiButton } from '../../../shared/ui'

defineProps<{ canImport?: boolean; canSources?: boolean; canStorage?: boolean; canRecommendations?: boolean; canAi?: boolean; canAccount?: boolean }>()
defineEmits<{ openGeneral: []; openSources: []; openImport: []; openStorage: []; openRecommendations: []; openAi: []; openAccount: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
</script>

<template>
  <nav :class="$style.directory" :aria-label="t('settings')">
    <UiButton id="open-general-settings" :class="$style.entry" @click="$emit('openGeneral')">
      <Settings2 :size="24" aria-hidden="true" />
      <span :class="$style.copy">
        <strong>{{ t('settingsGeneral') }}</strong>
        <span>{{ t('settingsGeneralDescription') }}</span>
      </span>
      <ChevronRight :size="18" aria-hidden="true" />
    </UiButton>
    <UiButton v-if="canSources" id="open-source-settings" :class="$style.entry" @click="$emit('openSources')">
      <RadioTower :size="24" aria-hidden="true" />
      <span :class="$style.copy">
        <strong>{{ t('sources.title') }}</strong>
        <span>{{ t('sources.directoryDescription') }}</span>
      </span>
      <ChevronRight :size="18" aria-hidden="true" />
    </UiButton>
    <UiButton v-if="canStorage" id="open-storage-settings" :class="$style.entry" @click="$emit('openStorage')">
      <HardDrive :size="24" aria-hidden="true" />
      <span :class="$style.copy">
        <strong>{{ t('settingsStorage') }}</strong>
        <span>{{ t('settingsStorageDescription') }}</span>
      </span>
      <ChevronRight :size="18" aria-hidden="true" />
    </UiButton>
    <UiButton v-if="canRecommendations" id="open-recommendation-settings" :class="$style.entry" @click="$emit('openRecommendations')">
      <SlidersHorizontal :size="24" aria-hidden="true" />
      <span :class="$style.copy">
        <strong>{{ t('recAdmin.title') }}</strong>
        <span>{{ t('recAdmin.directory') }}</span>
      </span>
      <ChevronRight :size="18" aria-hidden="true" />
    </UiButton>
    <UiButton v-if="canAi" id="open-ai-settings" :class="$style.entry" @click="$emit('openAi')">
      <Sparkles :size="24" aria-hidden="true" />
      <span :class="$style.copy">
        <strong>{{ t('aiAdmin.title') }}</strong>
        <span>{{ t('aiAdmin.directory') }}</span>
      </span>
      <ChevronRight :size="18" aria-hidden="true" />
    </UiButton>
    <UiButton v-if="canImport" id="open-import" :class="$style.entry" @click="$emit('openImport')">
      <Upload :size="24" aria-hidden="true" />
      <span :class="$style.copy">
        <strong>{{ t('importTitle') }}</strong>
        <span>{{ t('settingsTransferDescription') }}</span>
      </span>
      <ChevronRight :size="18" aria-hidden="true" />
    </UiButton>
    <UiButton v-if="canAccount" id="open-account-settings" :class="$style.entry" @click="$emit('openAccount')">
      <UserRound :size="24" aria-hidden="true" />
      <span :class="$style.copy">
        <strong>{{ t('settingsAccount') }}</strong>
        <span>{{ t('settingsAccountDescription') }}</span>
      </span>
      <ChevronRight :size="18" aria-hidden="true" />
    </UiButton>
  </nav>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.directory {
  display: grid;
  gap: 0;
}

.directory .entry {
  justify-content: flex-start;

  @include type.text-align-start;

  min-inline-size: 0;
  padding: var(--space-md);
  border-color: transparent;
  background: transparent;
  border-radius: var(--radius-artwork);
  min-block-size: 5rem;
}

.directory .entry + .entry {
  border-block-start-color: var(--glass-border);
}

.directory .entry:hover, .directory .entry:focus-visible {
  background: var(--color-hover);
}

.copy {
  display: grid;
  flex: 1;
  gap: var(--space-xs);
  min-inline-size: 0;
}

.copy > span {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
  @include type.text-weight(regular);

  overflow-wrap: anywhere;
}
</style>
