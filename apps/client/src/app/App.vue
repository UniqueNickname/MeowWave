<script setup lang="ts">
import type { WorkspaceSection } from '../pages/workspace'
import type { AppLocale, Messages } from '../shared/i18n'
import type { Theme } from '../shared/theme'
import { ArrowLeft, Settings } from '@lucide/vue'
import { computed, nextTick, onMounted, onUnmounted, ref, watch, watchSyncEffect } from 'vue'
import { useI18n } from 'vue-i18n'
import { useAccountSession } from '../features/account-session'
import { useLibrarySync } from '../features/library-sync'
import { AccessPage } from '../pages/access'
import { AccountPage } from '../pages/account'
import { SettingsPage, StorageSettingsPage } from '../pages/settings'
import { WorkspacePage } from '../pages/workspace'
import { applyLocale } from '../shared/i18n'
import { isNativeApp } from '../shared/platform'
import { applyTheme, getInitialTheme } from '../shared/theme'
import { UiButton, UiNotifications } from '../shared/ui'
import { ImportPanel } from '../widgets/import-panel'
import { PreferencesPanel } from '../widgets/preferences-panel'

const { locale, t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const theme = ref<Theme>(getInitialTheme())
const nativeApp = isNativeApp()
const session = useAccountSession()
const { account } = session
const libraryRevision = ref(0)
const updateLibrary = useLibrarySync(
  () => nativeApp && account.value?.status === 'active' ? account.value.id : null,
  () => { void session.loadProfile() },
  () => { libraryRevision.value++ },
)
const section = ref<WorkspaceSection>(readSection())
const canManageStorage = computed(() => account.value?.status === 'active' && account.value.role === 'admin')
const settingsChild = computed(() => ['general-settings', 'storage-settings', 'account', 'import'].includes(section.value))
const sectionHashes: Record<WorkspaceSection, string> = {
  catalog: '#/',
  library: '#/library',
  'library-playlists': '#/library/playlists',
  'library-albums': '#/library/albums',
  'library-artists': '#/library/artists',
  settings: '#/settings',
  'general-settings': '#/settings/general',
  'storage-settings': '#/settings/storage',
  account: '#/settings/account',
  import: '#/settings/transfer',
  downloads: '#/downloads',
  radio: '#/radio',
  history: '#/history',
  frequent: '#/frequent',
}

function readSection(): WorkspaceSection {
  switch (location.hash) {
    case '#/account':
    case '#/settings/account': return 'account'
    case '#/settings': return 'settings'
    case '#/settings/general': return 'general-settings'
    case '#/settings/storage': return 'storage-settings'
    case '#/import':
    case '#/settings/transfer': return 'import'
    case '#/library': return 'library'
    case '#/library/playlists': return 'library-playlists'
    case '#/library/albums': return 'library-albums'
    case '#/library/artists': return 'library-artists'
    case '#/downloads': return 'downloads'
    case '#/radio': return 'radio'
    case '#/history': return 'history'
    case '#/frequent': return 'frequent'
    default: return 'catalog'
  }
}

function allowed(next: WorkspaceSection): WorkspaceSection {
  if (next === 'storage-settings' && !canManageStorage.value) return 'settings'
  if (next === 'import' && account.value?.status !== 'active') return 'settings'
  return next
}

function syncSection() {
  const requested = readSection()
  // Wait for the session to restore before rejecting an administrator's deep link.
  const next = account.value ? allowed(requested) : requested
  if (next !== requested) history.replaceState(null, '', sectionHashes[next])
  section.value = next
}

function navigate(requested: WorkspaceSection, replace = false) {
  const next = allowed(requested)
  if (next === section.value) return
  const hash = sectionHashes[next]
  if (replace) history.replaceState(null, '', hash)
  else history.pushState(null, '', hash)
  syncSection()
}

onMounted(() => {
  window.addEventListener('popstate', syncSection)
  window.addEventListener('hashchange', syncSection)
})
onUnmounted(() => {
  window.removeEventListener('popstate', syncSection)
  window.removeEventListener('hashchange', syncSection)
})
watch(section, async () => {
  await nextTick()
  document.querySelector<HTMLElement>('#workspace-heading, #standalone-settings-heading')?.focus()
})
watch(account, (current, previous) => {
  if (!current && previous) navigate('catalog', true)
  else if (current) syncSection()
})

watchSyncEffect(() => applyLocale(locale.value))
watchSyncEffect(() => applyTheme(theme.value))
</script>

<template>
  <UiNotifications />
  <main v-if="!nativeApp" :class="$style.preview">
    <h1>MeowWave</h1>
    <PreferencesPanel v-model="theme" />
  </main>
  <template v-else>
    <WorkspacePage
      v-if="account"
      :account="account"
      :session="session"
      :section="section"
      :update-library="updateLibrary"
      :library-revision="libraryRevision"
      @navigate="navigate"
    >
      <UiButton v-if="settingsChild" id="settings-directory-back" variant="ghost" :class="$style['settings-back']" @click="navigate('settings')">
        <ArrowLeft :size="18" aria-hidden="true" /> {{ t('settings') }}
      </UiButton>
      <SettingsPage
        v-if="section === 'settings'" :can-import="account.status === 'active'" :can-storage="canManageStorage" can-account
        @open-general="navigate('general-settings')" @open-storage="navigate('storage-settings')"
        @open-import="navigate('import')" @open-account="navigate('account')"
      />
      <PreferencesPanel v-else-if="section === 'general-settings'" v-model="theme" />
      <StorageSettingsPage v-else-if="section === 'storage-settings' && canManageStorage" :key="account.id" @expired="session.loadProfile" />
      <ImportPanel v-else-if="section === 'import' && account.status === 'active'" />
      <AccountPage
        v-else-if="section === 'account'" :account="account" :session="session"
        :update-library="updateLibrary" :library-revision="libraryRevision"
        @playlist-draft-changed="libraryRevision++"
      />
    </WorkspacePage>
    <main v-else-if="section === 'settings' || section === 'general-settings'" :class="$style.preview">
      <UiButton id="settings-back" variant="ghost" @click="navigate(section === 'general-settings' ? 'settings' : 'catalog')">
        <ArrowLeft :size="18" aria-hidden="true" /> {{ t('back') }}
      </UiButton>
      <h1 id="standalone-settings-heading" tabindex="-1">
        {{ t(section === 'general-settings' ? 'settingsGeneral' : 'settings') }}
      </h1>
      <PreferencesPanel v-if="section === 'general-settings'" v-model="theme" />
      <SettingsPage v-else @open-general="navigate('general-settings')" />
    </main>
    <template v-else>
      <UiButton id="open-settings" :class="$style['access-settings']" variant="ghost" :aria-label="t('settings')" @click="navigate('settings')">
        <Settings :size="21" aria-hidden="true" />
      </UiButton>
      <AccessPage :session="session" />
    </template>
  </template>
</template>

<style module lang="scss">
.preview {
  max-inline-size: 42rem;
  margin: auto;
  padding: var(--space-lg);
}

.settings-back {
  margin-block-end: var(--space-md);
}

.access-settings {
  position: absolute;
  inset-block-start: var(--space-sm);
  inset-inline-end: var(--space-sm);
}
</style>
