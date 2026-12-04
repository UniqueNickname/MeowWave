import { invoke, isTauri } from '@tauri-apps/api/core'

export interface RuntimeInfo {
  platform: string
  architecture: string
  version: string
}

export async function getNativeRuntime(): Promise<RuntimeInfo | null> {
  if (!isTauri()) return null

  try {
    return await invoke<RuntimeInfo>('native_runtime')
  } catch {
    throw new Error('NATIVE_RUNTIME_UNAVAILABLE')
  }
}
