import type { AndroidAccountView, AndroidSyncView, RuntimeInfo } from '../../../shared/platform'
import { onMounted, onUnmounted, ref } from 'vue'
import { androidAccount, getNativeRuntime } from '../../../shared/platform'

const errors: Record<string, string> = {
  INVALID_SERVER_URL: 'devicePairEndpointInvalid',
  PAIRING_QR_INVALID: 'androidAccount.invalidQr',
  PAIRING_SERVER_MISMATCH: 'devicePairServerMismatch',
  PAIRING_UNAVAILABLE: 'devicePairExpired',
  CAMERA_UNAVAILABLE: 'androidAccount.cameraUnavailable',
  SERVER_TLS_INVALID: 'androidAccount.tlsInvalid',
  SERVER_UNREACHABLE: 'authUnreachable',
  SERVICE_UNAVAILABLE: 'authServiceUnavailable',
  VALIDATION_FAILED: 'authValidation',
  AUTH_INVALID_CREDENTIALS: 'authInvalidCredentials',
  AUTH_SESSION_EXPIRED: 'authExpired',
  AUTH_REAUTH_REQUIRED: 'authReauthRequired',
  ACCOUNT_BLOCKED: 'authAccountBlocked',
  ACCOUNT_DELETED: 'authAccountDeleted',
  DEVICE_REVOKED: 'authDeviceRevoked',
  DEVICE_NOT_FOUND: 'deviceNotFound',
  AUTH_SESSION_REVOKED: 'authSessionRevoked',
  AUTH_FORBIDDEN: 'authForbidden',
  AUTH_ALREADY_CONNECTED: 'authAlreadyConnected',
  CREDENTIAL_STORAGE_UNAVAILABLE: 'authCredentialStorageUnavailable',
  RATE_LIMIT_EXCEEDED: 'authRateLimit',
  SYNC_STORAGE_UNAVAILABLE: 'syncSnapshotFailed',
  SNAPSHOT_TOO_LARGE: 'syncSnapshotFailed',
}

export function accountError(code: string | null) {
  return code ? errors[code] ?? 'authUnexpected' : ''
}

const signedOutErrors = new Set([
  'AUTH_SESSION_EXPIRED', 'ACCOUNT_BLOCKED', 'ACCOUNT_DELETED',
  'DEVICE_REVOKED', 'AUTH_SESSION_REVOKED', 'PAIRING_UNAVAILABLE',
])

export function useAndroidAccount() {
  const runtime = ref<RuntimeInfo | null>()
  const account = ref<AndroidAccountView>()
  const busy = ref(false)
  const error = ref('')
  const syncStatus = ref<AndroidSyncView>()
  const syncError = ref('')
  let syncTimer: ReturnType<typeof setTimeout> | undefined
  let syncing = false
  let timer: ReturnType<typeof setTimeout> | undefined
  let alive = true

  function stopPolling() {
    clearTimeout(timer)
    timer = undefined
  }

  function schedulePoll() {
    stopPolling()
    if (alive && !document.hidden && account.value?.state === 'pairing' && account.value.code && !error.value) {
      timer = setTimeout(() => { void run(androidAccount.poll) }, 2000)
    }
  }

  function scheduleSync(delay = 0) {
    clearTimeout(syncTimer)
    if (!alive || document.hidden || account.value?.state !== 'signed_in' || account.value.must_change_password) return
    syncTimer = setTimeout(() => { void syncStep() }, delay)
  }

  async function syncStep() {
    const current = account.value
    if (busy.value || syncing || current?.state !== 'signed_in' || current.must_change_password) return
    syncing = true
    try {
      const result = await androidAccount.syncStatus()
      if (account.value === current) {
        syncStatus.value = result ?? undefined
        syncError.value = ''
      }
    } catch (reason) {
      if (account.value === current) {
        const code = typeof reason === 'string' ? reason : reason instanceof Error ? reason.message : 'UNEXPECTED_RESPONSE'
        if (signedOutErrors.has(code)) {
          account.value = { state: 'signed_out' }
          error.value = accountError(code)
        }
        else syncError.value = accountError(code)
      }
    } finally {
      syncing = false
      scheduleSync(syncError.value || syncStatus.value && syncStatus.value.state !== 'syncing' ? 3000 : 350)
    }
  }

  async function requestSync() {
    try {
      await androidAccount.wakeSync()
      scheduleSync()
    } catch {
      syncError.value = 'syncSnapshotFailed'
    }
  }

  async function run(action: () => Promise<AndroidAccountView>) {
    if (busy.value || !alive) return
    stopPolling()
    busy.value = true
    error.value = ''
    try {
      const result = await action()
      if (alive) {
        const previous = account.value
        account.value = result
        if (result.state !== 'signed_in' || previous?.state !== 'signed_in' || previous.account_id !== result.account_id) {
          syncStatus.value = undefined
          syncError.value = ''
        }
      }
    } catch (reason) {
      if (!alive) return
      const code = typeof reason === 'string' ? reason : reason instanceof Error ? reason.message : 'UNEXPECTED_RESPONSE'
      if (signedOutErrors.has(code)) account.value = { state: 'signed_out' }
      error.value = accountError(code)
    } finally {
      busy.value = false
      schedulePoll()
      scheduleSync()
    }
  }

  async function checkRuntime() {
    if (busy.value) return
    busy.value = true
    error.value = ''
    try {
      const result = await getNativeRuntime()
      runtime.value = result?.platform === 'android' ? result : null
    } catch {
      runtime.value = null
    } finally {
      busy.value = false
    }
    if (runtime.value) await run(androidAccount.status)
  }

  function visibilityChanged() {
    if (document.hidden) {
      stopPolling()
      clearTimeout(syncTimer)
    }
    else if (account.value?.state === 'signed_in' && !busy.value) void run(androidAccount.status)
    else schedulePoll()
  }

  onMounted(() => {
    document.addEventListener('visibilitychange', visibilityChanged)
    void checkRuntime()
  })
  onUnmounted(() => {
    alive = false
    stopPolling()
    clearTimeout(syncTimer)
    document.removeEventListener('visibilitychange', visibilityChanged)
  })
  return { runtime, account, busy, error, syncStatus, syncError, checkRuntime, run, requestSync }
}
