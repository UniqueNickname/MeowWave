<script setup lang="ts">
import type {WorkspaceSection} from '../pages/workspace';
import type {AppLocale, Messages} from '../shared/i18n';
import type {Theme} from '../shared/theme';
import { ArrowLeft, Settings } from '@lucide/vue'
import { nextTick, onMounted, onUnmounted, ref, watch, watchSyncEffect } from 'vue'
import { useI18n } from 'vue-i18n'
import { useAccountSession } from '../features/account-session'
import { useLibrarySync } from '../features/library-sync'
import { AccessPage } from '../pages/access'
import { AccountPage } from '../pages/account'
import { SettingsPage } from '../pages/settings'
import { WorkspacePage  } from '../pages/workspace'
import {  applyLocale  } from '../shared/i18n'
import { isNativeApp } from '../shared/platform'
import { applyTheme, getInitialTheme  } from '../shared/theme'
import { UiButton } from '../shared/ui'
import { ImportPanel } from '../widgets/import-panel'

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

function readSection(): WorkspaceSection {
  switch (location.hash) {
    case '#/account': return 'account'
    case '#/settings': return 'settings'
    case '#/import': return 'import'
    case '#/downloads': return 'downloads'
    default: return 'catalog'
  }
}

function syncSection() {
  section.value = readSection()
}

function navigate(next: WorkspaceSection, replace = false) {
  if (next === section.value) return
  const hash = next === 'catalog' ? '#/' : `#/${next}`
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
})

watchSyncEffect(() => applyLocale(locale.value))
watchSyncEffect(() => applyTheme(theme.value))
</script>

<template>
  <main v-if="!nativeApp" :class="$style.preview">
    <h1>MeowWave</h1>
    <SettingsPage v-model="theme" />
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
      <SettingsPage v-if="section === 'settings'" v-model="theme" :can-import="account.status === 'active'" @open-import="navigate('import')" />
      <ImportPanel v-else-if="section === 'import'" />
      <AccountPage
        v-else-if="section === 'account'" :account="account" :session="session"
        :update-library="updateLibrary" :library-revision="libraryRevision"
        @playlist-draft-changed="libraryRevision++"
      />
    </WorkspacePage>
    <main v-else-if="section === 'settings'" :class="$style.preview">
      <UiButton id="settings-back" variant="ghost" @click="navigate('catalog')">
        <ArrowLeft :size="18" aria-hidden="true" /> {{ t('back') }}
      </UiButton>
      <h1 id="standalone-settings-heading" tabindex="-1">
        {{ t('settings') }}
      </h1>
      <SettingsPage v-model="theme" />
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

.access-settings {
  position: absolute;
  inset-block-start: var(--space-sm);
  inset-inline-end: var(--space-sm);
}
</style>
