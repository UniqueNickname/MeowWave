import type { NativeCommand } from './native-commands.generated'
import { invoke as tauriInvoke } from '@tauri-apps/api/core'

/** Every UI command must be present in the native command manifest. */
type NativeOptions = Parameters<typeof tauriInvoke>

const active = new Set<Promise<unknown>>()
const maintenance = new Set<NativeCommand>(['set_download_directory', 'restart_for_directory_migration', 'cancel_directory_migration'])
let suspended: Promise<void> | undefined
let resume: (() => void) | undefined

/** Stop new UI I/O, then drain the already-started commands before copying. */
export async function beginProfileMove() {
  if (suspended) throw new Error('DOWNLOAD_BUSY')
  suspended = new Promise<void>((resolve) => { resume = resolve })
  await Promise.allSettled([...active])
}

export function endProfileMove() {
  const release = resume
  suspended = undefined
  resume = undefined
  release?.()
}

export function invoke<T>(command: NativeCommand, ...args: [NativeOptions[1]?, NativeOptions[2]?]): Promise<T> {
  if (suspended && !maintenance.has(command)) {
    return suspended.then(() => invoke<T>(command, ...args))
  }
  const task = Promise.resolve(tauriInvoke<T>(command, ...args))
  active.add(task)
  const finish = () => { active.delete(task) }
  void task.then(finish, finish)
  return task
}
