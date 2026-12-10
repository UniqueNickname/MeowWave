<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { WorkspaceSection } from '../model/section'
import { ArrowLeft, ArrowRight, Download, House, Search, Settings, UserRound } from '@lucide/vue'
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiField, UiIconButton } from '../../../shared/ui'

defineProps<{ active: boolean; localPlayer: boolean; section: WorkspaceSection; canBack: boolean; canForward: boolean }>()
defineEmits<{ navigate: [section: WorkspaceSection]; home: []; search: []; back: []; forward: [] }>()
const query = defineModel<string>({ required: true })
const searchField = ref<InstanceType<typeof UiField>>()
defineExpose({ focusSearch: () => searchField.value?.focus() })
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
</script>

<template>
  <header :class="$style.topbar">
    <div :class="$style.history">
      <UiIconButton :label="t('back')" :disabled="!canBack" @click="$emit('back')">
        <ArrowLeft :size="19" aria-hidden="true" />
      </UiIconButton>
      <UiIconButton :label="t('forward')" :disabled="!canForward" @click="$emit('forward')">
        <ArrowRight :size="19" aria-hidden="true" />
      </UiIconButton>
    </div>
    <form v-if="active" id="catalog-search" role="search" :class="$style.search" @submit.prevent="$emit('search')">
      <UiIconButton :label="t('home')" @click="$emit('home')">
        <House :size="20" aria-hidden="true" />
      </UiIconButton>
      <UiField
        id="catalog-query" ref="searchField" v-model="query" type="search" :label="t('catalogQuery')"
        :max-length="200" autocomplete="off" inline-label key-shortcut="Control+K"
      >
        <template #icon>
          <Search :size="18" />
        </template>
      </UiField>
      <UiButton type="submit" :class="$style.submit" variant="ghost" :aria-label="t('catalogSubmit')" :title="t('catalogSubmit')">
        <Search :size="19" aria-hidden="true" />
      </UiButton>
    </form>
    <nav :class="$style.navigation" :aria-label="t('appNavigation')">
      <UiIconButton v-if="localPlayer" id="open-downloads" :label="t('downloadsTitle')" :aria-current="section === 'downloads' ? 'page' : undefined" @click="$emit('navigate', 'downloads')">
        <Download :size="19" aria-hidden="true" />
      </UiIconButton>
      <UiIconButton id="open-settings" :label="t('settings')" :aria-current="section === 'settings' ? 'page' : undefined" @click="$emit('navigate', 'settings')">
        <Settings :size="19" aria-hidden="true" />
      </UiIconButton>
      <UiIconButton id="open-account" :label="t('authAccount')" :aria-current="section === 'account' ? 'page' : undefined" @click="$emit('navigate', 'account')">
        <UserRound :size="19" aria-hidden="true" />
      </UiIconButton>
    </nav>
  </header>
</template>

<style module lang="scss">
@use '../../../shared/styles/breakpoints' as screen;

.topbar {
  grid-column: 1 / -1;
  display: grid;
  grid-template-columns: minmax(0, 1fr) minmax(0, 38rem) minmax(0, 1fr);
  align-items: center;
  gap: var(--space-sm);
  padding-inline: var(--space-sm);
}

.history, .navigation {
  display: flex;
  align-items: center;
  gap: var(--space-xs);
}

.navigation {
  grid-column: 3;
  justify-content: flex-end;
}

.search {
  grid-column: 2;
  display: grid;
  grid-template-columns: auto minmax(0, 1fr) auto;
  align-items: center;
  gap: var(--space-xs);
  min-inline-size: 0;
}

.search input:focus-visible {
  outline: none;
}

.submit {
  padding-inline: var(--space-sm);
}

.navigation [aria-current='page'] {
  background: var(--color-selected);
}

@include screen.screen-max(tablet) {
  .topbar {
    grid-template-columns: 1fr auto;
  }

  .navigation {
    grid-column: 2;
    grid-row: 1;
  }

  .search {
    grid-column: 1 / -1;
    grid-row: 2;
  }
}
</style>
