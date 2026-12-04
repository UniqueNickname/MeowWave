<script setup lang="ts">
import type { AccountSession } from '../../../features/account-session'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { Account } from '../../../shared/platform'
import { LogOut } from '@lucide/vue'
import { onUnmounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { AccountDevices } from '../../../features/manage-devices'
import { updateLibrarySnapshot } from '../../../shared/platform'
import { UiButton, UiPanel } from '../../../shared/ui'

const { account, session } = defineProps<{ account: Account; session: AccountSession }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { busy, errorKey } = session
const updating = ref(false)
const snapshotStatus = ref<keyof Messages>()
const snapshotError = ref<keyof Messages>()
let operationId: string | undefined
let mounted = true
onUnmounted(() => { mounted = false })

async function updateSnapshot() {
  if (updating.value || busy.value) return
  operationId ??= crypto.randomUUID()
  updating.value = true
  snapshotStatus.value = 'syncSnapshotLoading'
  snapshotError.value = undefined
  try {
    await updateLibrarySnapshot(operationId)
    operationId = undefined
    snapshotStatus.value = 'syncSnapshotUpdated'
  } catch (error) {
    snapshotStatus.value = undefined
    if (error === 'AUTH_SESSION_EXPIRED' && mounted) void session.loadProfile()
    switch (error) {
      case 'RATE_LIMIT_EXCEEDED': snapshotError.value = 'authRateLimit'; break
      case 'SNAPSHOT_TOO_LARGE': snapshotError.value = 'syncSnapshotTooLarge'; break
      case 'SYNC_STORAGE_UNAVAILABLE': snapshotError.value = 'syncSnapshotStorage'; break
      default: snapshotError.value = 'syncSnapshotFailed'
    }
  } finally {
    updating.value = false
  }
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
    <AccountDevices v-if="account.status === 'active'" @expired="session.loadProfile" />
    <section v-if="account.status === 'active'" :class="$style.snapshot" aria-labelledby="sync-snapshot-heading">
      <h3 id="sync-snapshot-heading">
        {{ t('syncSnapshotTitle') }}
      </h3>
      <UiButton id="sync-snapshot" :disabled="busy || updating" @click="updateSnapshot">
        {{ t('syncSnapshotAction') }}
      </UiButton>
      <p v-if="snapshotStatus" role="status" :class="$style.muted">
        {{ t(snapshotStatus) }}
      </p>
      <p v-if="snapshotError" role="alert" :class="$style.error">
        {{ t(snapshotError) }}
      </p>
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

.snapshot {
  margin-block: var(--space-md);
}

.snapshot h3 {
  @include type.text-style(section);

  margin-block: 0 var(--space-sm);
}

.error {
  color: var(--color-error);
}
</style>
