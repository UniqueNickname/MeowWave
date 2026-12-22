import { computed, readonly, ref, watch } from 'vue'
import { clearAmbientBackground, readAmbientBackground, readBackgroundVariant, saveAmbientBackground } from '../platform'
import { readPreference, writePreference } from '../preferences'

export interface BackgroundSettings {
  onTrack: boolean
  onCollection: boolean
}

export interface BackgroundContext {
  collectionArtwork?: string | null
  trackArtwork?: string | null
  isPlaying?: boolean
  trackDownloaded?: boolean
}

const key = 'meowwave.ambient-background'
const defaults: BackgroundSettings = { onTrack: true, onCollection: true }

function readSettings(): BackgroundSettings {
  try {
    const value: unknown = JSON.parse(readPreference(key) ?? 'null')
    if (typeof value === 'object' && value !== null) {
      return {
        onTrack: 'onTrack' in value && typeof value.onTrack === 'boolean' ? value.onTrack : defaults.onTrack,
        onCollection: 'onCollection' in value && typeof value.onCollection === 'boolean' ? value.onCollection : defaults.onCollection,
      }
    }
  } catch {
    // Saved preferences can be missing or invalid; use the static wallpaper.
  }
  return { ...defaults }
}

export function requestedBackgroundArtwork(context: BackgroundContext, settings: BackgroundSettings) {
  if (settings.onCollection && context.collectionArtwork)
    return { artwork: context.collectionArtwork, pin: false }
  if (settings.onTrack && context.isPlaying && context.trackArtwork)
    return { artwork: context.trackArtwork, pin: Boolean(context.trackDownloaded) }
}

/** Ordered fallback chain, with an open collection taking precedence over a playing track. */
export function resolveBackgroundCandidates(
  context: BackgroundContext,
  settings: BackgroundSettings,
  customImage: string | null,
  defaultImage: string,
): string[] {
  const candidates = [
    settings.onCollection ? context.collectionArtwork : null,
    settings.onTrack && context.isPlaying ? context.trackArtwork : null,
    customImage,
    defaultImage,
  ]
  return [...new Set(candidates.filter((value): value is string => !!value))]
}

export function createBackgroundPreferences() {
  const settings = ref(readSettings())
  const customImage = ref<string | null>(null)
  const busy = ref(false)
  let loaded = false
  let loading: Promise<void> | undefined
  let revision = 0

  function load() {
    if (loaded) return Promise.resolve()
    if (loading) return loading
    const token = revision
    loading = readAmbientBackground().then((image) => {
      if (token === revision) {
        customImage.value = image
        loaded = true
      }
    }).catch(() => {
      // Missing or inaccessible local files should never block the app.
    }).finally(() => {
      loading = undefined
    })
    return loading
  }

  function updateSetting(name: keyof BackgroundSettings, value: boolean) {
    const next = { ...settings.value, [name]: value }
    if (!writePreference(key, JSON.stringify(next))) return false
    settings.value = next
    return true
  }

  async function upload(file: File) {
    if (busy.value) return
    busy.value = true
    try {
      await load()
      ++revision
      customImage.value = await saveAmbientBackground(file)
      loaded = true
    } finally {
      busy.value = false
    }
  }

  async function reset() {
    if (busy.value) return
    busy.value = true
    try {
      await load()
      ++revision
      await clearAmbientBackground()
      customImage.value = null
      loaded = true
      const next = { onTrack: false, onCollection: false }
      if (!writePreference(key, JSON.stringify(next))) throw new Error('BACKGROUND_PREFERENCE_SAVE')
      settings.value = next
    } finally {
      busy.value = false
    }
  }

  return { settings: readonly(settings), customImage: readonly(customImage), busy: readonly(busy), load, updateSetting, upload, reset }
}

let preferences: ReturnType<typeof createBackgroundPreferences> | undefined

/** Single device-scoped preference shared by the workspace and general settings. */
export function useBackgroundPreferences() {
  return preferences ??= createBackgroundPreferences()
}

export function useSharedBackgroundVariant(context: () => BackgroundContext, settings: () => BackgroundSettings, profile: () => string | undefined) {
  const request = computed(() => requestedBackgroundArtwork(context(), settings()))
  const ready = ref<{ source: string, image: string, profile: string }>()
  const source = computed(() => request.value?.artwork)
  const improved = computed(() => {
    const current = ready.value
    return current && current.source === source.value && current.profile === profile() ? current.image : undefined
  })
  const fallback = computed(() => source.value && !improved.value ? source.value : undefined)
  watch([source, () => request.value?.pin, profile], ([artwork, pin, owner], _, onCleanup) => {
    ready.value = undefined
    if (!owner || !artwork?.startsWith('data:image/')) return
    let active = true
    let timeout: ReturnType<typeof setTimeout> | undefined
    onCleanup(() => { active = false; if (timeout) clearTimeout(timeout) })
    async function attempt() {
      const image = await readBackgroundVariant(artwork!, Boolean(pin)).catch(() => null)
      if (!active) return
      if (image) { ready.value = { source: artwork!, image, profile: owner! }; return }
      timeout = setTimeout(() => { void attempt() }, 5000)
    }
    void attempt()
  }, { immediate: true })
  return { improved, fallback }
}
