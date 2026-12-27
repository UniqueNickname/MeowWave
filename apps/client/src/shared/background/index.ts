import type { BackgroundArtworkLabel } from '../platform/ambient-background'
import { computed, readonly, ref, watch } from 'vue'
import { clearAmbientBackground, readAmbientBackground, readBackgroundVariant, saveAmbientBackground } from '../platform'
import { readPreference, writePreference } from '../preferences'

export interface BackgroundSettings {
  onTrack: boolean
  onCollection: boolean
}

export interface BackgroundContext {
  collectionKey?: string
  collectionArtwork?: string | null
  collectionArtworkPending?: boolean
  trackArtwork?: string | null
  isPlaying?: boolean
  trackDownloaded?: boolean
  collectionLabel?: BackgroundArtworkLabel
  trackLabel?: BackgroundArtworkLabel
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
    return { artwork: context.collectionArtwork, pin: false, ...(context.collectionLabel ? { label: context.collectionLabel } : {}) }
  // An eligible open playlist takes precedence even while its cover is read.
  if (settings.onCollection && context.collectionArtworkPending) return
  if (settings.onTrack && context.isPlaying && context.trackArtwork)
    return { artwork: context.trackArtwork, pin: Boolean(context.trackDownloaded), ...(context.trackLabel ? { label: context.trackLabel } : {}) }
}

/** Only authoritative ready background variants may replace the static wallpaper. */
export function resolveBackgroundCandidates(
  improved: string | undefined,
  customImage: string | null,
  defaultImage: string,
): string[] {
  return [...new Set([improved, customImage, defaultImage].filter((value): value is string => !!value))]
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
  const ready = ref<{ source: string, image: string, profile: string, collection?: string }>()
  const source = computed(() => request.value?.artwork)
  const collection = computed(() => {
    const value = context()
    return settings().onCollection && (value.collectionArtwork || value.collectionArtworkPending) ? value.collectionKey : undefined
  })
  const improved = computed(() => {
    const current = ready.value
    if (!current || current.profile !== profile() || current.collection !== collection.value) return
    // A ready backdrop must not disappear just because the same playlist's
    // cover metadata is being refreshed. Actual navigation, explicit cover
    // change, disabling contextual backgrounds and profile changes invalidate it.
    if (collection.value || current.source === source.value) return current.image
  })
  watch([source, () => request.value?.pin, profile, collection, () => JSON.stringify(request.value?.label ?? null)], ([artwork, pin, owner, key, label], _, onCleanup) => {
    if (!improved.value) ready.value = undefined
    if (!owner || !artwork?.startsWith('data:image/')) return
    let active = true
    let timeout: ReturnType<typeof setTimeout> | undefined
    onCleanup(() => { active = false; if (timeout) clearTimeout(timeout) })
    async function attempt() {
      const context = JSON.parse(label) as BackgroundArtworkLabel | null
      const image = await (context ? readBackgroundVariant(artwork!, Boolean(pin), context) : readBackgroundVariant(artwork!, Boolean(pin))).catch(() => null)
      if (!active) return
      if (image) { ready.value = { source: artwork!, image, profile: owner!, collection: key }; return }
      timeout = setTimeout(() => { void attempt() }, 5000)
    }
    void attempt()
  }, { immediate: true })
  return { improved }
}
