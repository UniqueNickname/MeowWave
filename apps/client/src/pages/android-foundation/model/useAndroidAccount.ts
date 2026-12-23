import type { AndroidAccountView, RuntimeInfo } from '../../../shared/platform'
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
  AUTH_SESSION_REVOKED: 'authSessionRevoked',
  AUTH_FORBIDDEN: 'authForbidden',
  AUTH_ALREADY_CONNECTED: 'authAlreadyConnected',
  CREDENTIAL_STORAGE_UNAVAILABLE: 'authCredentialStorageUnavailable',
  RATE_LIMIT_EXCEEDED: 'authRateLimit',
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

  async function run(action: () => Promise<AndroidAccountView>) {
    if (busy.value || !alive) return
    stopPolling()
    busy.value = true
    error.value = ''
    try {
      const result = await action()
      if (alive) account.value = result
    } catch (reason) {
      if (!alive) return
      const code = typeof reason === 'string' ? reason : reason instanceof Error ? reason.message : 'UNEXPECTED_RESPONSE'
      if (signedOutErrors.has(code)) account.value = { state: 'signed_out' }
      error.value = accountError(code)
    } finally {
      busy.value = false
      schedulePoll()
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
    if (document.hidden) stopPolling()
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
    document.removeEventListener('visibilitychange', visibilityChanged)
  })
  return { runtime, account, busy, error, checkRuntime, run }
}
