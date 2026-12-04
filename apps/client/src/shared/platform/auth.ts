import type { components } from '@meowwave/api-client'
import { invoke } from '@tauri-apps/api/core'

export type Account = components['schemas']['User']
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

export function logoutAccount(): Promise<void> {
  return invoke('auth_logout')
}

export function readAccountDevices(cursor: string | null): Promise<AccountDevicesPage> {
  return invoke('auth_devices', { cursor })
}

export function revokeAccountDevice(deviceId: string): Promise<void> {
  return invoke('auth_revoke_device', { deviceId })
}
