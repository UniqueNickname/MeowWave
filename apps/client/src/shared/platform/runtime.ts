import type { InjectionKey } from 'vue'
import type { PlatformServices } from './services'
import { isTauri } from '@tauri-apps/api/core'
import { inject, provide, ref } from 'vue'
import { controlAudio, openAudioFile } from './audio'
import { connectAccount, logoutAccount, readAccount } from './auth'
import { cancelDownload, readDownloads, readDownloadStatus, removeDownload, startDownload } from './downloads'
import { invoke } from './invoke'
import { requirePlatformService } from './services'

export interface PlatformCapabilities {
  playback: boolean
  media_session: boolean
  managed_storage: boolean
  storage_access_framework: boolean
  secure_credentials: boolean
  notifications: boolean
  downloads: boolean
  background_tasks: boolean
  background_playback: boolean
}

export interface RuntimeInfo {
  platform: string
  architecture: string
  version: string
  capabilities?: Partial<PlatformCapabilities>
}

const unavailable: Readonly<PlatformCapabilities> = Object.freeze({
  playback: false,
  media_session: false,
  managed_storage: false,
  storage_access_framework: false,
  secure_credentials: false,
  notifications: false,
  downloads: false,
  background_tasks: false,
  background_playback: false,
})

const legacyWindows: Readonly<PlatformCapabilities> = Object.freeze({
  ...unavailable,
  playback: true,
  media_session: true,
  managed_storage: true,
  secure_credentials: true,
  downloads: true,
})

export async function getNativeRuntime(): Promise<RuntimeInfo | null> {
  if (!isTauri()) return null
  try {
    return await invoke<RuntimeInfo>('native_runtime')
  } catch {
    throw new Error('NATIVE_RUNTIME_UNAVAILABLE')
  }
}

export function platformCapabilities(runtime: RuntimeInfo | null): Readonly<PlatformCapabilities> {
  // New bridges advertise each feature. Only the old Windows bridge is known to
  // implement the legacy baseline. Partial payloads never inherit capabilities.
  if (!runtime?.capabilities) return runtime?.platform === 'windows' ? legacyWindows : unavailable
  const reported = runtime.capabilities
  return Object.freeze({
    playback: reported.playback === true,
    media_session: reported.media_session === true,
    managed_storage: reported.managed_storage === true,
    storage_access_framework: reported.storage_access_framework === true,
    secure_credentials: reported.secure_credentials === true,
    notifications: reported.notifications === true,
    downloads: reported.downloads === true,
    background_tasks: reported.background_tasks === true,
    background_playback: reported.background_playback === true,
  })
}

type BoundService = 'playback' | 'managedStorage' | 'secureCredentials' | 'downloads'

const serviceCapability = {
  playback: 'playback',
  managedStorage: 'managed_storage',
  secureCredentials: 'secure_credentials',
  downloads: 'downloads',
} as const satisfies Record<BoundService, keyof PlatformCapabilities>

type ServiceBindings = Partial<PlatformServices>
const nativeBindings: ServiceBindings = {
  playback: { control: controlAudio, openRecording: openAudioFile },
  managedStorage: { list: readDownloads, remove: removeDownload },
  secureCredentials: { connect: connectAccount, profile: readAccount, logout: logoutAccount },
  downloads: { start: startDownload, cancel: cancelDownload, status: readDownloadStatus },
}

export interface PlatformAdapter {
  capabilities: () => Promise<Readonly<PlatformCapabilities>>
  service: <K extends BoundService>(key: K) => Promise<PlatformServices[K]>
}

export function createPlatformAdapter(readRuntime = getNativeRuntime, bindings = nativeBindings): PlatformAdapter {
  let known: Promise<Readonly<PlatformCapabilities>> | undefined
  function capabilities() {
    return known ??= readRuntime().then(platformCapabilities).catch((error: unknown) => {
      known = undefined
      throw error
    })
  }

  return {
    capabilities,
    async service<K extends BoundService>(key: K) {
      return requirePlatformService<PlatformServices[K]>((await capabilities())[serviceCapability[key]] ? bindings[key] : undefined)
    },
  }
}

const platformKey: InjectionKey<PlatformAdapter> = Symbol('platform-adapter')

export function providePlatformAdapter(adapter = createPlatformAdapter()) {
  provide(platformKey, adapter)
}

export function usePlatformAdapter() {
  return inject(platformKey, createPlatformAdapter, true)
}

export function usePlatformCapabilities() {
  const platform = usePlatformAdapter()
  const capabilities = ref<Readonly<PlatformCapabilities>>()
  void platform.capabilities().then(value => { capabilities.value = value }, () => { capabilities.value = unavailable })
  return capabilities
}
