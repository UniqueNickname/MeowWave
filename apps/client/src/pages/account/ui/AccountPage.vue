<script setup lang="ts">
import type { AccountSession } from '../../../features/account-session'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { Account } from '../../../shared/platform'
import { LogOut, RefreshCw, UserRound } from '@lucide/vue'
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { AccountDevices } from '../../../features/manage-devices'
import { LikeConflicts } from '../../../features/review-like-conflicts'
import { PlaylistCreationConflicts } from '../../../features/review-playlist-creations'
import { PlaylistRemovalConflicts } from '../../../features/review-playlist-removals'
import { PlaylistRenameConflicts } from '../../../features/review-playlist-renames'
import { UiButton, UiPanel } from '../../../shared/ui'
import UsernameSettings from './UsernameSettings.vue'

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
    <div :class="$style.identity">
      <div :class="$style['account-hero']">
        <span :class="$style.avatar" aria-hidden="true"><UserRound :size="40" /></span>
        <h2 id="auth-account">
          {{ account.username }}
        </h2>
      </div>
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
      <p v-if="errorKey" role="alert" :class="$style.error">
        {{ t(errorKey) }}
      </p>
      <UiButton id="auth-signout" :disabled="busy" @click="session.logout">
        <LogOut :size="18" aria-hidden="true" /> {{ t('authSignOut') }}
      </UiButton>
    </div>
    <div :class="$style.devices">
      <AccountDevices v-if="account.status === 'active'" :server-url="session.serverUrl.value" :desktop-authorized="account.desktop_authorized" @expired="session.loadProfile" />
      <section v-if="account.status === 'active'" :class="$style.snapshot" :aria-label="t('syncSnapshotTitle')">
        <div :class="$style['snapshot-header']">
          <h3>{{ t('syncSnapshotTitle') }}</h3>
          <UiButton variant="ghost" :disabled="busy || updating" @click="updateSnapshot">
            <RefreshCw :size="18" aria-hidden="true" /> {{ t('storageRefresh') }}
          </UiButton>
        </div>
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
    </div>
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

.snapshot {
  margin-block: var(--space-md);
}

.error {
  color: var(--color-error);
}

.identity, .devices {
  display: grid;
  align-content: start;
  gap: var(--space-lg);
  min-inline-size: 0;
}

.account-hero, .snapshot-header {
  display: flex;
  align-items: center;
  gap: var(--space-md);
}

.account-hero h2, .snapshot-header h3 {
  margin: 0;
}

.snapshot-header {
  justify-content: space-between;
}

.avatar {
  display: grid;
  place-items: center;
  flex: none;
  inline-size: 88px;
  block-size: 88px;
  border-radius: var(--radius-pill);
  background: var(--color-elevated);
  color: var(--color-accent);
}

:global(:root[data-ambient-desktop]) .profile {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 24rem), 1fr));
  align-items: start;
  gap: 48px;
  padding: 0;
  border: 0;
  background: transparent;
}

:global(:root[data-ambient-desktop]) .identity > button {
  justify-self: start;
}
</style>
