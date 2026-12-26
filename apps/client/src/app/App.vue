<script setup lang="ts">
import type { WorkspaceSection } from '../pages/workspace'
import type { BackgroundContext } from '../shared/background'
import type { AppLocale, Messages } from '../shared/i18n'
import type { LocalAudioDraft } from '../shared/platform'
import type { Theme } from '../shared/theme'
import { ArrowLeft, ChevronRight, Settings } from '@lucide/vue'
import { computed, nextTick, onMounted, onUnmounted, ref, watch, watchSyncEffect } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRoute, useRouter } from 'vue-router'
import { useAccountSession } from '../features/account-session'
import { useLibrarySync } from '../features/library-sync'
import { AccessPage } from '../pages/access'
import { AccountPage } from '../pages/account'
import { AiSettingsPage, RecommendationSettingsPage, SettingsPage, SourcesSettingsPage, StorageSettingsPage } from '../pages/settings'
import { routeSection, sectionLocation, WorkspacePage } from '../pages/workspace'
import { resolveBackgroundCandidates, useBackgroundPreferences, useSharedBackgroundVariant } from '../shared/background'
import defaultBackground from '../shared/background/assets/ambient-aurora.png'
import { applyLocale } from '../shared/i18n'
import { canAdminister, createPlatformAdapter, getNativeRuntime, isNativeApp, providePlatformAdapter, provideWindowChrome } from '../shared/platform'
import { applyTheme, getInitialTheme } from '../shared/theme'
import { UiAmbientBackground, UiButton, UiNotifications, UiWindowControls, useWindowDragRegion } from '../shared/ui'
import { ImportPanel, provideImportJobs, provideLocalAudioImport } from '../widgets/import-panel'
import { PreferencesPanel } from '../widgets/preferences-panel'

const { locale, t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const theme = ref<Theme>(getInitialTheme())
const ambient = useBackgroundPreferences()
const backgroundContext = ref<BackgroundContext>({})
const displayedBackground = ref('')
const nonDefaultBackground = computed(() => Boolean(displayedBackground.value && displayedBackground.value !== defaultBackground))

onMounted(() => { void ambient.load() })
const nativeApp = isNativeApp()
const desktopAdmin = ref<boolean>()
const platform = createPlatformAdapter(async () => {
  try {
    const runtime = await getNativeRuntime()
    desktopAdmin.value = runtime?.platform === 'windows'
    return runtime
  } catch (reason) {
    desktopAdmin.value = false
    throw reason
  }
})
providePlatformAdapter(platform)
const windowChrome = provideWindowChrome()
const { available: windowChromeAvailable } = windowChrome
const dragWindow = useWindowDragRegion(windowChrome)
const supportsSourceSettings = ref<boolean>()
if (nativeApp) {
  void platform.capabilities().then(capability => {
    supportsSourceSettings.value = capability.playback && capability.downloads
  }, () => { supportsSourceSettings.value = false })
}
const session = useAccountSession()
const { account } = session
const sharedBackground = useSharedBackgroundVariant(() => backgroundContext.value, () => ambient.settings.value,
  () => account.value ? JSON.stringify([session.serverUrl.value, account.value.id]) : undefined)
const backgroundCandidates = computed(() => resolveBackgroundCandidates(sharedBackground.improved.value, ambient.customImage.value, defaultBackground))
const libraryRevision = ref(0)
const updateLibrary = useLibrarySync(
  () => nativeApp && account.value?.status === 'active' ? account.value.id : null,
  () => { void session.loadProfile() },
  () => { libraryRevision.value++ },
)
const importJobs = provideImportJobs(updateLibrary)
const localAudioImport = provideLocalAudioImport()
const importProfileKey = computed(() => nativeApp && account.value?.status === 'active' ? JSON.stringify([session.serverUrl.value, account.value.id]) : null)
watch(importProfileKey, (key) => {
  localAudioImport.setProfile(key)
  void importJobs.setProfile(key)
}, { immediate: true, flush: 'sync' })
const router = useRouter()
const route = useRoute()
const section = computed(() => routeSection(route))
const canManageStorage = computed(() => canAdminister(account.value))
const canManageRecommendations = computed(() => canManageStorage.value && desktopAdmin.value === true)
const canManageSources = computed(() => account.value?.status === 'active' && supportsSourceSettings.value === true)
const canOpenSources = computed(() => canManageSources.value || canManageRecommendations.value)
const standaloneSettings = computed(() => section.value === 'settings' || section.value === 'general-settings')
const settingsChild = computed(() => ['general-settings', 'source-settings', 'storage-settings', 'recommendation-settings', 'ai-settings', 'account', 'import'].includes(section.value))
function allowed(next: WorkspaceSection): WorkspaceSection {
  if (next === 'source-settings' && (account.value?.status !== 'active'
    || (supportsSourceSettings.value === false && (!canManageStorage.value || desktopAdmin.value === false)))) return 'settings'
  if (next === 'storage-settings' && !canManageStorage.value) return 'settings'
  if (next === 'recommendation-settings' && (!canManageStorage.value || desktopAdmin.value === false)) return 'settings'
  if (next === 'ai-settings' && (!canManageStorage.value || desktopAdmin.value === false)) return 'settings'
  if (next === 'catalog-editor' && (!canManageStorage.value || desktopAdmin.value === false || account.value?.network_reauth_required)) return 'catalog'
  if (next === 'import' && account.value?.status !== 'active') return 'settings'
  return next
}

const localAudioEditorActive = ref(false)
watch(section, (current) => {
  if (current !== 'catalog-editor' && current !== 'import') localAudioEditorActive.value = false
})
watch(() => account.value?.id, () => { localAudioEditorActive.value = false })

function openLocalAudioDraft(draft: LocalAudioDraft) {
  if (!canManageRecommendations.value || account.value?.network_reauth_required) return
  localAudioEditorActive.value = true
  const state = { localAudioDraftTitle: draft.title, localAudioDraftProfile: JSON.stringify([session.serverUrl.value, account.value?.id]) }
  if (draft.kind === 'recording') {
    void router.push({ name: 'recording-create', params: { albumId: draft.releaseId }, state: { ...state, localAudioDraftDuration: draft.durationMs } })
  } else {
    void router.push({ name: draft.kind === 'artist' ? 'artist-create' : 'album-create', state })
  }
}

function navigate(requested: WorkspaceSection, replace = false) {
  const target = sectionLocation(allowed(requested))
  void (replace ? router.replace(target) : router.push(target))
}

function selectSourceScope(scope: 'device' | 'global') {
  void router.replace({ name: 'source-settings', query: scope === 'global' ? { scope } : {} })
}

function enforceSection() {
  if (!account.value) return
  if (allowed(section.value) !== section.value) navigate(allowed(section.value), true)
  else if (section.value === 'source-settings' && route.query.scope === 'global'
    && (!canManageStorage.value || desktopAdmin.value === false)) selectSourceScope('device')
}

watch(section, async () => {
  enforceSection()
  await nextTick()
  document.querySelector<HTMLElement>('#workspace-heading, #standalone-settings-heading')?.focus({ preventScroll: true })
})
watch([supportsSourceSettings, desktopAdmin, canManageStorage, () => route.query.scope], enforceSection)
watch(account, (current, previous) => {
  if (!current || current.id !== previous?.id) backgroundContext.value = {}
  if (!current && previous) navigate('catalog', true)
  else if (current) enforceSection()
})

// Prevent dropped local files from navigating the webview outside an upload target.
function preventFileNavigation(event: DragEvent) {
  if (event.dataTransfer?.types.includes('Files'))
    event.preventDefault()
}

onMounted(() => {
  window.addEventListener('dragover', preventFileNavigation)
  window.addEventListener('drop', preventFileNavigation)
})
onUnmounted(() => {
  void importJobs.setProfile(null)
  window.removeEventListener('dragover', preventFileNavigation)
  window.removeEventListener('drop', preventFileNavigation)
})

watchSyncEffect(() => applyLocale(locale.value))
watchSyncEffect(() => applyTheme(theme.value))
// The Penpot desktop refinement must never alter the Android layout.
watchSyncEffect(() => {
  document.documentElement.toggleAttribute('data-ambient-desktop', desktopAdmin.value === true)
})
onUnmounted(() => document.documentElement.removeAttribute('data-ambient-desktop'))
</script>

<template>
  <UiNotifications />
  <div :class="$style['ambient-layer']">
    <UiAmbientBackground :candidates="backgroundCandidates" :default-image="defaultBackground" @displayed="displayedBackground = $event" />
  </div>
  <main v-if="!nativeApp" :class="$style.preview">
    <h1>MeowWave</h1>
    <PreferencesPanel v-model="theme" :non-default-background="nonDefaultBackground" />
  </main>
  <template v-else>
    <header
      v-if="!account && (!standaloneSettings || windowChromeAvailable)"
      :class="[$style['access-header'], { [$style['access-chrome']]: windowChromeAvailable }]"
      :data-window-drag-region="windowChromeAvailable ? '' : undefined" @mousedown="dragWindow"
    >
      <UiWindowControls />
      <UiButton v-if="!standaloneSettings" id="open-settings" variant="ghost" :aria-label="t('settings')" @click="navigate('settings')">
        <Settings :size="21" aria-hidden="true" />
      </UiButton>
    </header>
    <WorkspacePage
      v-if="account" :key="JSON.stringify([session.serverUrl.value, account.id])"
      :account="account"
      :monitor-storage="desktopAdmin === true && canManageStorage && account.desktop_authorized === true && !account.network_reauth_required"
      :session="session"
      :section="section"
      :update-library="updateLibrary"
      :library-revision="libraryRevision"
      @navigate="navigate" @background-context="backgroundContext = $event"
    >
      <Teleport v-if="settingsChild" :to="section === 'source-settings' ? '#source-breadcrumb' : '#settings-page-back'" :disabled="!desktopAdmin" defer>
        <UiButton id="settings-directory-back" variant="ghost" :class="$style['settings-back']" :data-source-back="section === 'source-settings' && desktopAdmin ? '' : undefined" :data-settings-icon-back="section !== 'source-settings' && desktopAdmin ? '' : undefined" :aria-label="t('settings')" @click="navigate('settings')">
          <ArrowLeft v-if="section !== 'source-settings' || !desktopAdmin" :size="18" aria-hidden="true" />
          <span v-if="section === 'source-settings' || !desktopAdmin">{{ t('settings') }}</span>
          <ChevronRight v-if="section === 'source-settings' && desktopAdmin" :size="20" aria-hidden="true" />
        </UiButton>
      </Teleport>
      <SettingsPage
        v-if="section === 'settings'" :can-import="account.status === 'active'" :can-sources="canOpenSources" :can-storage="canManageStorage" :can-recommendations="canManageRecommendations" :can-ai="canManageRecommendations" can-account
        @open-general="navigate('general-settings')" @open-sources="navigate('source-settings')" @open-storage="navigate('storage-settings')"
        @open-recommendations="navigate('recommendation-settings')" @open-ai="navigate('ai-settings')"
        @open-import="navigate('import')" @open-account="navigate('account')"
      />
      <PreferencesPanel v-else-if="section === 'general-settings'" :key="importProfileKey ?? 'general'" v-model="theme" :non-default-background="nonDefaultBackground" />
      <SourcesSettingsPage
        v-else-if="section === 'source-settings' && canOpenSources"
        :can-device="canManageSources" :can-global="canManageRecommendations" :can-storage="canManageStorage"
        :scope="route.query.scope === 'global' ? 'global' : 'device'"
        @select-scope="selectSourceScope" @open-storage="navigate('storage-settings')" @expired="session.loadProfile"
      />
      <StorageSettingsPage v-else-if="section === 'storage-settings' && canManageStorage" :key="account.id" @expired="session.loadProfile" />
      <RecommendationSettingsPage v-else-if="section === 'recommendation-settings' && canManageRecommendations" :key="account.id" @expired="session.loadProfile" @open-collection="(kind, id) => router.push({ name: 'recommendation', params: { kind, id } })" />
      <AiSettingsPage v-else-if="section === 'ai-settings' && canManageRecommendations" :key="account.id" @expired="session.loadProfile" />
      <ImportPanel
        v-else-if="account.status === 'active' && (section === 'import' || (section === 'catalog-editor' && localAudioEditorActive))"
        v-show="section === 'import'" :key="importProfileKey ?? 'preview'" :can-propose-local-audio="canManageRecommendations && !account.network_reauth_required" @local-audio-draft="openLocalAudioDraft"
      />
      <AccountPage
        v-else-if="section === 'account'" :account="account" :session="session"
        :update-library="updateLibrary" :library-revision="libraryRevision"
        @playlist-draft-changed="libraryRevision++"
      />
    </WorkspacePage>
    <main v-else-if="standaloneSettings" :class="[$style.preview, { [$style['with-window-chrome']]: windowChromeAvailable }]">
      <UiButton id="settings-back" variant="ghost" @click="navigate(section === 'general-settings' ? 'settings' : 'catalog')">
        <ArrowLeft :size="18" aria-hidden="true" /> {{ t('back') }}
      </UiButton>
      <h1 id="standalone-settings-heading" tabindex="-1">
        {{ t(section === 'general-settings' ? 'settingsGeneral' : 'settings') }}
      </h1>
      <PreferencesPanel v-if="section === 'general-settings'" v-model="theme" :non-default-background="nonDefaultBackground" />
      <SettingsPage v-else @open-general="navigate('general-settings')" />
    </main>
    <AccessPage v-else :session="session" />
  </template>
</template>

<style module lang="scss">
@use '../shared/styles/typography' as type;

:global(#app) {
  position: relative;
  isolation: isolate;
  min-block-size: 100vh;
}

.ambient-layer {
  position: fixed;
  inset: 0;
  z-index: -1;
  pointer-events: none;
}

.preview {
  max-inline-size: 42rem;
  margin: auto;
  padding: var(--space-lg);
}

.settings-back {
  margin-block-end: var(--space-md);
}

.settings-back[data-settings-icon-back] {
  inline-size: 42px;
  block-size: 42px;
  min-inline-size: 42px;
  margin: 0;
  padding: 0;
  border: 1px solid var(--glass-border);
  border-radius: 50%;
  background: var(--ag-control-fill);
  color: var(--color-text-secondary);
}

.settings-back[data-source-back] {
  inline-size: 144px;
  justify-content: space-between;
  margin: 0;
  padding-inline: 6px;
  background: transparent;
  color: var(--color-text-secondary);

  @include type.text-style(lead);
}

.access-header {
  position: absolute;
  inset-block-start: var(--space-sm);
  inset-inline-end: var(--space-sm);
  display: flex;
  justify-content: flex-end;
  align-items: center;
  gap: var(--space-xs);
}

.access-chrome {
  inset-inline-start: var(--space-sm);
  min-block-size: var(--control-size);
  justify-content: space-between;
}

.preview.with-window-chrome {
  padding-block-start: calc(var(--control-size) + var(--space-lg));
}
</style>
