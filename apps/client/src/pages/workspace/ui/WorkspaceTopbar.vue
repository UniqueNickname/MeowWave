<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { WorkspaceSection } from '../model/section'
import { ArrowLeft, ArrowRight, Download, House, LibraryBig, LogOut, Radio, Search, Settings, UserRound } from '@lucide/vue'
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiDropdownMenu, UiField, UiIconButton } from '../../../shared/ui'
import { isLibrarySection, isSettingsSection } from '../model/section'

const props = defineProps<{ active: boolean; downloadsSupported: boolean; section: WorkspaceSection; homeActive?: boolean; libraryActive?: boolean; canBack: boolean; canForward: boolean; username: string; accountBusy: boolean }>()
const emit = defineEmits<{ navigate: [section: WorkspaceSection]; home: []; search: []; back: []; forward: []; logout: [] }>()
const query = defineModel<string>({ required: true })
const searchField = ref<InstanceType<typeof UiField>>()
defineExpose({ focusSearch: () => searchField.value?.focus() })
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const accountActions = computed(() => [
  { id: 'account', label: t('authAccount') },
  { id: 'settings', label: t('settings') },
  { id: 'logout', label: t('authSignOut'), disabled: props.accountBusy },
])

function accountAction(id: string) {
  if (id === 'logout') emit('logout')
  else if (id === 'account' || id === 'settings') emit('navigate', id)
}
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
      <UiIconButton :label="t('home')" :aria-current="homeActive ? 'page' : undefined" @click="$emit('home')">
        <House :size="20" aria-hidden="true" />
      </UiIconButton>
      <UiField
        id="catalog-query" ref="searchField" v-model="query" type="search" :label="t('catalogQuery')"
        :max-length="200" autocomplete="off" inline-label key-shortcut="Control+K" :icon-submit-label="t('catalogSubmit')"
      >
        <template #icon>
          <Search :size="18" aria-hidden="true" />
        </template>
      </UiField>
      <UiIconButton id="open-library" :label="t('library')" :aria-current="(libraryActive || isLibrarySection(section)) ? 'page' : undefined" @click="$emit('navigate', 'library')">
        <LibraryBig :size="19" aria-hidden="true" />
      </UiIconButton>
      <UiIconButton id="open-radio" :label="t('radioTitle')" :aria-current="section === 'radio' ? 'page' : undefined" @click="$emit('navigate', 'radio')">
        <Radio :size="19" aria-hidden="true" />
      </UiIconButton>
      <UiIconButton v-if="downloadsSupported" id="open-downloads" :label="t('downloadsTitle')" :aria-current="section === 'downloads' ? 'page' : undefined" @click="$emit('navigate', 'downloads')">
        <Download :size="19" aria-hidden="true" />
      </UiIconButton>
    </form>
    <nav :class="$style.navigation" :aria-label="t('appNavigation')">
      <UiIconButton id="open-settings" :label="t('settings')" :aria-current="section !== 'account' && isSettingsSection(section) ? 'page' : undefined" @click="$emit('navigate', 'settings')">
        <Settings :size="19" aria-hidden="true" />
      </UiIconButton>
      <UiDropdownMenu trigger-id="open-account" :label="t('authAccount')" :header="username" :actions="accountActions" :current="section === 'account'" full-size @select="accountAction">
        <template #trigger>
          <UserRound :size="19" aria-hidden="true" />
        </template>
        <template #action="{ action }">
          <UserRound v-if="action.id === 'account'" :size="17" aria-hidden="true" />
          <Settings v-else-if="action.id === 'settings'" :size="17" aria-hidden="true" />
          <LogOut v-else :size="17" aria-hidden="true" />
          {{ action.label }}
        </template>
      </UiDropdownMenu>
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
  padding-block-end: var(--space-sm);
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
  grid-template-columns: auto minmax(0, 1fr);
  grid-auto-columns: auto;
  grid-auto-flow: column;
  align-items: center;
  gap: var(--space-xs);
  min-inline-size: 0;
}

.navigation [aria-current='page'], .search [aria-current='page'] {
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
