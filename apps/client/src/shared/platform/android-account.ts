import { invoke } from './invoke'

export type AndroidAccountView =
  | { state: 'signed_out' }
  | { state: 'pairing', server_url: string, device_name: string, code: string | null, expires_at: string | null }
  | { state: 'signed_in', server_id: string, server_url: string, account_id: string, username: string, device_id: string, must_change_password: boolean, offline: boolean, notice: string | null }

// Only sanitized account state crosses IPC; camera payload and credentials are handled natively.
export const androidAccount = {
  status: () => invoke<AndroidAccountView>('android_auth_status'),
  login: (serverUrl: string, username: string, password: string) =>
    invoke<AndroidAccountView>('android_auth_login', { serverUrl, username, password }),
  scan: (prompt: string) => invoke<AndroidAccountView>('android_auth_scan', { prompt }),
  claim: () => invoke<AndroidAccountView>('android_auth_claim'),
  poll: () => invoke<AndroidAccountView>('android_auth_poll'),
  cancel: () => invoke<AndroidAccountView>('android_auth_cancel'),
  logout: () => invoke<AndroidAccountView>('android_auth_logout'),
  changePassword: (currentPassword: string, newPassword: string) =>
    invoke<AndroidAccountView>('android_auth_change_password', { currentPassword, newPassword }),
}
