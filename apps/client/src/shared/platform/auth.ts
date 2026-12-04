import { invoke } from '@tauri-apps/api/core'
import type { components } from '@meowwave/api-client'

export type Account = components['schemas']['User']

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
