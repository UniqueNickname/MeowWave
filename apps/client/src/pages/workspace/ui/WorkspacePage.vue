<script setup lang="ts">
import { House, LibraryBig, LogOut, Search, Settings } from '@lucide/vue'
import { onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import type { AccountSession } from '../../../features/account-session'
import { AccountDevices } from '../../../features/manage-devices'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { Account, CatalogFilter } from '../../../shared/platform'
import { BrandMark, UiButton, UiField, UiPanel } from '../../../shared/ui'
import { useCatalog } from '../model/useCatalog'
import CatalogResults from './CatalogResults.vue'

const { account, session } = defineProps<{ account: Account, session: AccountSession }>()
defineEmits<{ settings: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { busy, errorKey } = session
const searchField = ref<InstanceType<typeof UiField>>()
const query = ref('')
const { view, items, cursor, loading, error, load, show } = useCatalog(session.loadProfile)

function search() {
  const term = query.value.trim()
  if (!term) {
    home()
    return
  }
  const filter = view.value.kind === 'search' ? view.value.filter : undefined
  show({ kind: 'search', query: term, ...(filter ? { filter } : {}) })
}

function filterResults(filter?: CatalogFilter) {
  if (view.value.kind === 'search' && filter !== view.value.filter) {
    show({ kind: 'search', query: view.value.query, ...(filter ? { filter } : {}) })
  }
}

function home() {
  query.value = ''
  show({ kind: 'recent' })
}

function handleSearchShortcut(event: KeyboardEvent) {
  if (!(event.ctrlKey || event.metaKey) || event.altKey || event.key.toLowerCase() !== 'k') return
  if (!searchField.value || document.querySelector('dialog[open]')) return
  if (event.target instanceof HTMLElement && (event.target.isContentEditable || event.target.matches('input, textarea, select'))) return
  event.preventDefault()
  searchField.value.focus()
}

watch(() => account.status, (status) => {
  if (status === 'active') home()
}, { immediate: true })
onMounted(() => window.addEventListener('keydown', handleSearchShortcut))
onUnmounted(() => window.removeEventListener('keydown', handleSearchShortcut))
</script>

<template>
  <div class="workspace">
    <header class="topbar">
      <div class="wordmark"><BrandMark /> MeowWave</div>
      <form v-if="account.status === 'active'" id="catalog-search" role="search" class="search" @submit.prevent="search">
        <UiButton class="home-button" variant="ghost" :aria-label="t('home')" @click="home">
          <House :size="20" aria-hidden="true" />
        </UiButton>
        <UiField
          id="catalog-query"
          ref="searchField"
          v-model="query"
          type="search"
          :label="t('catalogQuery')"
          :max-length="200"
          autocomplete="off"
          inline-label
          key-shortcut="Control+K"
        >
          <template #icon><Search :size="18" /></template>
        </UiField>
        <UiButton type="submit" class="search-button" variant="ghost">{{ t('catalogSubmit') }}</UiButton>
      </form>
      <UiButton variant="ghost" @click="$emit('settings')">
        <Settings :size="19" aria-hidden="true" /> {{ t('settings') }}
      </UiButton>
    </header>
    <aside class="library">
      <h2><LibraryBig :size="19" aria-hidden="true" /> {{ t('library') }}</h2>
      <div v-if="view.kind === 'recent'" class="current"><House :size="18" aria-hidden="true" /> {{ t('home') }}</div>
    </aside>
    <main class="main">
      <header class="workspace-heading">
        <h1>{{ t(view.kind === 'search' ? 'catalogResults' : 'home') }}</h1>
      </header>
      <CatalogResults
        v-if="account.status === 'active'"
        :view="view"
        :items="items"
        :cursor="cursor"
        :loading="loading"
        :error="error"
        @filter="filterResults"
        @more="load"
      />
    </main>
    <UiPanel class="profile" aria-labelledby="profile-heading">
      <h2 id="profile-heading">{{ t('authAccount') }}</h2>
      <p id="auth-account">{{ account.username }}</p>
      <p v-if="account.status === 'must_change_password'" class="muted">{{ t('authPasswordRequired') }}</p>
      <AccountDevices v-if="account.status === 'active'" @expired="session.loadProfile" />
      <p v-if="errorKey" role="alert" class="error">{{ t(errorKey) }}</p>
      <UiButton id="auth-signout" :disabled="busy" @click="session.logout">
        <LogOut :size="18" aria-hidden="true" /> {{ t('authSignOut') }}
      </UiButton>
    </UiPanel>
  </div>
</template>

<style scoped>
.workspace {
  display: grid;
  grid-template-columns: minmax(9rem, 0.7fr) minmax(0, 3fr) minmax(12rem, 0.95fr);
  grid-template-rows: auto minmax(0, 1fr);
  block-size: 100vh;
  block-size: 100dvh;
  gap: var(--space-sm);
  padding: var(--space-sm);
}
.topbar { grid-column: 1 / -1; display: flex; justify-content: space-between; align-items: center; gap: var(--space-sm); padding-inline: var(--space-md); }
.search { display: grid; grid-template-columns: auto minmax(0, 1fr) auto; align-items: center; gap: var(--space-xs); inline-size: min(100%, 38rem); min-inline-size: 0; }
.home-button { padding-inline: var(--space-sm); }
.wordmark, .library h2, .current { display: flex; align-items: center; gap: var(--space-sm); }
.wordmark { font-weight: 730; font-size: 1.14rem; }
.wordmark > :first-child { font-size: 1.8rem; }
.library, .main {
  overflow: auto;
  border: 1px solid var(--color-panel-border);
  border-radius: var(--radius-panel);
  background: var(--color-surface);
  min-inline-size: 0;
  padding: var(--space-md);
}
.main {
  display: flex;
  flex-direction: column;
  padding: 0;
  background: var(--color-elevated);
}
.workspace-heading {
  padding: clamp(1rem, 3vw, 2rem);
  background: var(--fill-workspace-header) var(--color-surface);
  border-block-end: 1px solid var(--color-panel-border);
}
.library h2, .profile h2 { font-size: 1rem; margin-block: 0 var(--space-md); }
.current { min-block-size: var(--control-size); border-radius: var(--radius-control); background: var(--color-selected); color: var(--color-accent); padding-inline: var(--space-sm); }
h1 { margin: 0; font-size: clamp(1.7rem, 4vw, 2.45rem); letter-spacing: -0.035em; }
.profile { align-self: stretch; overflow: auto; }
#auth-account { overflow-wrap: anywhere; font-weight: 700; }
.muted { color: var(--color-text-secondary); }
.error { color: var(--color-error); }
@media (max-width: 46rem) {
  .workspace { block-size: auto; min-block-size: 100dvh; grid-template-columns: minmax(0, 1fr); grid-template-rows: auto minmax(18rem, 1fr) auto; }
  .library { display: none; }
  .topbar { flex-wrap: wrap; }
  .search { order: 1; inline-size: 100%; }
}
</style>
