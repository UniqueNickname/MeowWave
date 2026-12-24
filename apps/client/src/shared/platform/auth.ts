import type { components } from '@meowwave/api-client'
import { invoke } from './invoke'

export type Account = components['schemas']['User'] & { network_reauth_required?: boolean; desktop_authorized?: boolean; desktop_proof_ready?: boolean }
export type AccountDevice = components['schemas']['Device']

// Undefined is compatibility with a server predating desktop enrollment.
export function canAdminister(account: Account | null | undefined): boolean {
  return account?.status === 'active' && account.role === 'admin' && account.desktop_authorized !== false
}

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
  desktopEnrollment?: string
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

export interface AccountPairingQr {
  id: string
  qr_payload: string
  expires_at: string
}
export type AccountPairingStatus = components['schemas']['AccountPairingStatus']

export function createAccountPairing(phoneUrl: string): Promise<AccountPairingQr> {
  return invoke('auth_pairing_create', { phoneUrl })
}
export function readAccountPairing(pairingId: string): Promise<AccountPairingStatus> {
  return invoke('auth_pairing_status', { pairingId })
}
export function approveAccountPairing(pairingId: string, code: string): Promise<AccountPairingStatus> {
  return invoke('auth_pairing_approve', { pairingId, code })
}
export function cancelAccountPairing(pairingId: string): Promise<void> {
  return invoke('auth_pairing_cancel', { pairingId })
}

const invalidatedSessions = new Set(['AUTH_SESSION_EXPIRED', 'ACCOUNT_DELETED', 'ACCOUNT_BLOCKED', 'DEVICE_REVOKED', 'AUTH_SESSION_REVOKED', 'CREDENTIAL_STORAGE_UNAVAILABLE'])

export function isSessionInvalidated(reason: unknown): boolean {
  return typeof reason === 'string' && invalidatedSessions.has(reason)
}

export function requiresProfileRefresh(reason: unknown): boolean {
  return isSessionInvalidated(reason) || reason === 'AUTH_REAUTH_REQUIRED'
}
