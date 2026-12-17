import type { NativeCommand } from './native-commands.generated'
import { invoke as tauriInvoke } from '@tauri-apps/api/core'

/** Every UI command must be present in the native command manifest. */
type NativeOptions = Parameters<typeof tauriInvoke>

export function invoke<T>(command: NativeCommand, ...args: [NativeOptions[1]?, NativeOptions[2]?]): Promise<T> {
  return tauriInvoke<T>(command, ...args)
}
