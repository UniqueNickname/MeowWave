<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { ChevronRight, HardDrive, RadioTower, Settings, SlidersHorizontal, Sparkles, Upload, UserRound } from '@lucide/vue'
import { useI18n } from 'vue-i18n'
import { UiButton } from '../../../shared/ui'

defineProps<{ canImport?: boolean; canSources?: boolean; canStorage?: boolean; canRecommendations?: boolean; canAi?: boolean; canAccount?: boolean }>()
defineEmits<{ openGeneral: []; openSources: []; openImport: []; openStorage: []; openRecommendations: []; openAi: []; openAccount: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
</script>

<template>
  <nav :class="$style.directory" :aria-label="t('settings')">
    <UiButton id="open-general-settings" :class="$style.entry" @click="$emit('openGeneral')">
      <Settings :size="24" aria-hidden="true" />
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

@media (width > 46rem) {
  :global(:root[data-ambient-desktop]) .directory {
    gap: 2px;
  }

  :global(:root[data-ambient-desktop]) .directory .entry {
    position: relative;
    min-block-size: 78px;
    gap: 20px;
    padding: 12px 15px;
    border: 0;
    color: var(--color-text-primary);
  }

  :global(:root[data-ambient-desktop]) .entry + .entry::before {
    position: absolute;
    inset-block-start: 0;
    inset-inline: 17px;
    block-size: 1px;
    background: var(--glass-border);
    content: '';
  }

  :global(:root[data-ambient-desktop]) .entry > svg:first-child {
    inline-size: 46px;
    block-size: 46px;
    padding: 11px;
    border: 1px solid var(--glass-border);
    border-radius: 13px;
    background: var(--ag-control-fill);
    color: var(--color-text-secondary);
  }

  :global(:root[data-ambient-desktop]) .entry > svg:last-child {
    inline-size: 22px;
    block-size: 22px;
  }

  :global(:root[data-ambient-desktop]) .copy {
    gap: 5px;
  }

  :global(:root[data-ambient-desktop]) .copy strong {
    @include type.text-style(lead);
    @include type.text-weight(bold);
  }

  :global(:root[data-ambient-desktop]) .copy > span {
    @include type.text-style(body);
    @include type.text-weight(medium);
  }
}
</style>
