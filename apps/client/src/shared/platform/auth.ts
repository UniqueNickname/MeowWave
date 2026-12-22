import type { components } from '@meowwave/api-client'
import { invoke } from './invoke'

export type Account = components['schemas']['User'] & { network_reauth_required?: boolean }
export type AccountDevice = components['schemas']['Device']

interface AccountDevicesPage {
  items: AccountDevice[]
  current_device_id: string
  next_cursor: string | null
}

interface ConnectInput {
  serverUrl: string
  username: string
  password: string
  invite?: string
}

export function connectAccount(input: ConnectInput): Promise<Account> {
  return invoke('auth_connect', { input })
}

export function readAccount(): Promise<Account | null> {
  return invoke('auth_profile')
}

export function changeAccountUsername(username: string, currentPassword: string): Promise<Account> {
  return invoke('auth_change_username', { username, currentPassword })
}

export function logoutAccount(): Promise<void> {
  return invoke('auth_logout')
}

export function readAccountDevices(cursor: string | null): Promise<AccountDevicesPage> {
  return invoke('auth_devices', { cursor })
}

export function revokeAccountDevice(deviceId: string): Promise<void> {
  return invoke('auth_revoke_device', { deviceId })
}

const invalidatedSessions = new Set(['AUTH_SESSION_EXPIRED', 'ACCOUNT_DELETED', 'ACCOUNT_BLOCKED', 'DEVICE_REVOKED', 'AUTH_SESSION_REVOKED', 'CREDENTIAL_STORAGE_UNAVAILABLE'])

export function isSessionInvalidated(reason: unknown): boolean {
  return typeof reason === 'string' && invalidatedSessions.has(reason)
}

export function requiresProfileRefresh(reason: unknown): boolean {
  return isSessionInvalidated(reason) || reason === 'AUTH_REAUTH_REQUIRED'
}
