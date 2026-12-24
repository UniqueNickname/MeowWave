import type { Messages } from '../../../shared/i18n'
import type { Account } from '../../../shared/platform'
import { onMounted, ref } from 'vue'
import { changeAccountUsername, connectAccount, isNativeApp, isSessionInvalidated, logoutAccount, readAccount } from '../../../shared/platform'
import { readPreference, writePreference } from '../../../shared/preferences'

const lastServer = 'meowwave.server-url'
const errors: Record<string, keyof Messages> = {
  INVALID_SERVER_URL: 'authInvalidUrl',
  VALIDATION_FAILED: 'authValidation',
  AUTH_SESSION_EXPIRED: 'authExpired',
  AUTH_REAUTH_REQUIRED: 'authReauthRequired',
  ACCOUNT_BLOCKED: 'authAccountBlocked',
  DEVICE_REVOKED: 'authDeviceRevoked',
  AUTH_SESSION_REVOKED: 'authSessionRevoked',
  AUTH_FORBIDDEN: 'authForbidden',
  DESKTOP_ENROLLMENT_REQUIRED: 'authDesktopEnrollmentRequired',
  ACCOUNT_DELETED: 'authAccountDeleted',
  AUTH_USERNAME_TAKEN: 'authUsernameTaken',
  AUTH_ALREADY_CONNECTED: 'authAlreadyConnected',
  RATE_LIMIT_EXCEEDED: 'authRateLimit',
  SERVICE_UNAVAILABLE: 'authServiceUnavailable',
  SERVER_UNREACHABLE: 'authUnreachable',
  DEVICE_UNAVAILABLE: 'authDeviceUnavailable',
  SAVED_SESSION_UNREADABLE: 'authSavedSessionUnreadable',
  CREDENTIAL_STORAGE_UNAVAILABLE: 'authCredentialStorageUnavailable',
}

export function useAccountSession() {
  const account = ref<Account | null>(null)
  const serverUrl = ref(readPreference(lastServer) ?? 'http://127.0.0.1:8787')
  const busy = ref(false)
  const checkingProfile = ref(isNativeApp())
  const profileFailed = ref(false)
  const errorKey = ref<keyof Messages>()

  function showError(error: unknown, usingInvite = false) {
    if (error === 'AUTH_INVALID_CREDENTIALS') {
      errorKey.value = usingInvite ? 'authInvalidInvite' : 'authInvalidCredentials'
    } else {
      errorKey.value = typeof error === 'string' && Object.hasOwn(errors, error)
        ? errors[error]
        : 'authUnexpected'
    }
  }

  async function loadProfile() {
    if (busy.value) return
    busy.value = true
    checkingProfile.value = !account.value
    profileFailed.value = false
    errorKey.value = undefined
    try {
      account.value = await readAccount()
    } catch (error) {
      if (isSessionInvalidated(error) || error === 'SAVED_SESSION_UNREADABLE') account.value = null
      profileFailed.value = !isSessionInvalidated(error) && error !== 'SAVED_SESSION_UNREADABLE'
      showError(error)
    } finally {
      busy.value = false
      checkingProfile.value = false
    }
  }

  async function connect(username: string, password: string, invite?: string, desktopEnrollment?: string) {
    if (busy.value) return
    busy.value = true
    errorKey.value = undefined
    try {
      account.value = await connectAccount({
        serverUrl: serverUrl.value,
        username,
        password,
        ...(invite === undefined ? {} : { invite }),
        ...(desktopEnrollment ? { desktopEnrollment } : {}),
      })
      writePreference(lastServer, serverUrl.value.trim())
    } catch (error) {
      showError(error, invite !== undefined)
    } finally {
      busy.value = false
    }
  }

  async function renameUsername(username: string, currentPassword: string): Promise<keyof Messages | undefined> {
    if (busy.value) return 'authUnexpected'
    busy.value = true
    errorKey.value = undefined
    try {
      account.value = await changeAccountUsername(username, currentPassword)
      return undefined
    } catch (error) {
      const code = error && typeof error === 'object' && 'code' in error ? error.code : error
      if (isSessionInvalidated(code)) account.value = null
      return code === 'AUTH_INVALID_CREDENTIALS'
        ? 'authCurrentPasswordInvalid'
        : typeof code === 'string' && Object.hasOwn(errors, code) ? errors[code] : 'authUnexpected'
    } finally {
      busy.value = false
    }
  }

  async function logout() {
    if (busy.value) return
    busy.value = true
    errorKey.value = undefined
    try {
      await logoutAccount()
      account.value = null
    } catch (error) {
      if (isSessionInvalidated(error)) account.value = null
      showError(error)
    } finally {
      busy.value = false
    }
  }

  onMounted(() => {
    if (isNativeApp()) void loadProfile()
  })

  return { account, serverUrl, busy, checkingProfile, profileFailed, errorKey, loadProfile, connect, renameUsername, logout }
}

export type AccountSession = ReturnType<typeof useAccountSession>
