import type { NativeCommand } from './native-commands.generated'
import { invoke } from './invoke'

// Tauri InvokeOptions does not take an AbortSignal. A separate IPC message
// cancels the HTTP leg; the original promise still owns the pool slot.
export function invokeCollectionRead<T>(command: NativeCommand, args: Record<string, unknown>, signal?: AbortSignal): Promise<T> {
  if (!signal) return invoke(command, args)
  if (signal.aborted) return Promise.reject(signal.reason)
  const requestId = crypto.randomUUID()
  const abort = () => { void invoke('collection_cancel_read', { requestId }).catch(() => {}) }
  signal.addEventListener('abort', abort, { once: true })
  return invoke<T>(command, { ...args, requestId }).finally(() => signal.removeEventListener('abort', abort))
}
