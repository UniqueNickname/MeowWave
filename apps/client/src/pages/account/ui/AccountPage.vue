<script setup lang="ts">
import type { AccountSession } from '../../../features/account-session'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { Account } from '../../../shared/platform'
import { LogOut } from '@lucide/vue'
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { AccountDevices } from '../../../features/manage-devices'
import { LikeConflicts } from '../../../features/review-like-conflicts'
import { PlaylistCreationConflicts } from '../../../features/review-playlist-creations'
import { PlaylistRemovalConflicts } from '../../../features/review-playlist-removals'
import { PlaylistRenameConflicts } from '../../../features/review-playlist-renames'
import { UiButton, UiPanel } from '../../../shared/ui'
import UsernameSettings from './UsernameSettings.vue'
import YandexAccountSettings from './YandexAccountSettings.vue'
import YoutubeAccountSettings from './YoutubeAccountSettings.vue'

const { account, session, updateLibrary, libraryRevision } = defineProps<{
  account: Account
  session: AccountSession
  updateLibrary: () => Promise<void>
  libraryRevision: number
}>()
const emit = defineEmits<{ playlistDraftChanged: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { busy, errorKey } = session
const updating = ref(false)
const refreshKey = ref(0)
const snapshotStatus = ref<keyof Messages>()
const snapshotError = ref<keyof Messages>()

async function updateSnapshot() {
  if (updating.value || busy.value) return
  updating.value = true
  snapshotStatus.value = 'syncSnapshotLoading'
  snapshotError.value = undefined
  try {
    await updateLibrary()
    snapshotStatus.value = 'syncSnapshotUpdated'
  } catch (error) {
    snapshotStatus.value = undefined
    const code = error && typeof error === 'object' && 'code' in error ? error.code : error
    switch (code) {
      case 'RATE_LIMIT_EXCEEDED': snapshotError.value = 'authRateLimit'; break
      case 'OUTBOX_CONFLICT': snapshotError.value = 'syncChangesConflict'; break
      case 'SNAPSHOT_TOO_LARGE': snapshotError.value = 'syncSnapshotTooLarge'; break
      case 'SYNC_STORAGE_UNAVAILABLE': snapshotError.value = 'syncSnapshotStorage'; break
      default: snapshotError.value = 'syncSnapshotFailed'
    }
  } finally {
    refreshKey.value++
    updating.value = false
  }
}

function resolvePlaylistMetadata(action: 'discard' | 'retry') {
  if (snapshotError.value === 'syncChangesConflict') snapshotError.value = undefined
  emit('playlistDraftChanged')
  if (action === 'retry' && navigator.onLine) void updateSnapshot()
}
</script>

<template>
  <UiPanel :class="$style.profile" aria-labelledby="auth-account">
    <h2 id="auth-account">
      {{ account.username }}
    </h2>
    <p v-if="account.status === 'must_change_password'" :class="$style.muted">
      {{ t('authPasswordRequired') }}
    </p>
    <UsernameSettings v-if="account.status === 'active'" :account="account" :session="session" />
    <p v-if="account.status === 'active' && account.desktop_authorized === false" :class="$style.muted" role="status">
      {{ t('authDesktopPersonalSession') }}
    </p>
    <div v-else-if="account.desktop_authorized === true && account.desktop_proof_ready === false" :class="$style.error" role="alert">
      <p>{{ t('authDesktopProofPending') }}</p>
      <UiButton variant="ghost" :disabled="busy" @click="session.loadProfile">
        {{ t('authRetry') }}
      </UiButton>
    </div>
    <section v-if="account.status === 'active'" :class="$style.links" :aria-label="t('accountLinkedServices')">
      <h2>{{ t('accountLinkedServices') }}</h2>
      <YandexAccountSettings />
      <YoutubeAccountSettings />
    </section>
    <AccountDevices v-if="account.status === 'active'" :server-url="session.serverUrl.value" :desktop-authorized="account.desktop_authorized" @expired="session.loadProfile" />
    <section v-if="account.status === 'active'" :class="$style.snapshot" :aria-label="t('syncSnapshotTitle')">
      <p v-if="snapshotStatus" role="status" :class="$style.muted">
        {{ t(snapshotStatus) }}
      </p>
      <p v-if="snapshotError" role="alert" :class="$style.error">
        {{ t(snapshotError) }}
      </p>
      <PlaylistRemovalConflicts :refresh-key="refreshKey + libraryRevision" :disabled="busy || updating" @confirmed="updateSnapshot" @deletion-resolved="resolvePlaylistMetadata" />
      <PlaylistCreationConflicts :refresh-key="refreshKey + libraryRevision" :disabled="busy || updating" @resolved="resolvePlaylistMetadata" />
      <PlaylistRenameConflicts :refresh-key="refreshKey + libraryRevision" :disabled="busy || updating" @resolved="resolvePlaylistMetadata" />
      <LikeConflicts :refresh-key="refreshKey" :disabled="busy || updating" @confirmed="updateSnapshot" />
    </section>
    <p v-if="errorKey" role="alert" :class="$style.error">
      {{ t(errorKey) }}
    </p>
    <UiButton id="auth-signout" :disabled="busy" @click="session.logout">
      <LogOut :size="18" aria-hidden="true" /> {{ t('authSignOut') }}
    </UiButton>
  </UiPanel>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

:where(.profile) h2 {
  overflow-wrap: anywhere;

  @include type.text-style(section);

  margin-block: 0 var(--space-md);
}

.muted {
  color: var(--color-text-secondary);
}

.links {
  display: grid;
  gap: var(--space-md);
  margin-block: var(--space-md);
}

.links h2 {
  margin: 0;
}

.snapshot {
  margin-block: var(--space-md);
}

.error {
  color: var(--color-error);
}
</style>
