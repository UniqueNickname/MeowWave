import { beforeEach, describe, expect, it, vi } from 'vitest'
import { effectScope, nextTick, ref } from 'vue'
import { createBackgroundPreferences, requestedBackgroundArtwork, resolveBackgroundCandidates, useSharedBackgroundVariant } from '../src/shared/background'
import { clearAmbientBackground, readAmbientBackground, readBackgroundVariant, saveAmbientBackground } from '../src/shared/platform'

vi.mock('../src/shared/platform', () => ({
  readAmbientBackground: vi.fn(),
  readBackgroundVariant: vi.fn(),
  clearAmbientBackground: vi.fn(),
  saveAmbientBackground: vi.fn(),
}))

beforeEach(() => {
  localStorage.clear()
  vi.resetAllMocks()
  vi.mocked(readAmbientBackground).mockResolvedValue(null)
})

describe('ambient background', () => {
  const context = { collectionArtwork: 'album', trackArtwork: 'track', isPlaying: true }
  const both = { onCollection: true, onTrack: true }

  it('only requests a visible eligible source and marks downloaded tracks for offline retention', () => {
    expect(requestedBackgroundArtwork(context, { onCollection: false, onTrack: false })).toBeUndefined()
    expect(requestedBackgroundArtwork({ ...context, trackDownloaded: true }, both)).toEqual({ artwork: 'album', pin: false })
    expect(requestedBackgroundArtwork({ ...context, trackDownloaded: true }, { onCollection: false, onTrack: true })).toEqual({ artwork: 'track', pin: true })
    expect(requestedBackgroundArtwork({ ...context, isPlaying: false }, { onCollection: false, onTrack: true })).toBeUndefined()
  })

  it('records each track association even when two tracks share the same exact cover', async () => {
    const ctx = ref({ trackArtwork: 'data:image/png;base64,shared', isPlaying: true, trackDownloaded: true,
      trackLabel: { kind: 'recording' as const, entity_id: 'one', title: 'Track one', album: 'Album' } })
    vi.mocked(readBackgroundVariant).mockResolvedValue('enhanced')
    const scope = effectScope()
    try {
      scope.run(() => useSharedBackgroundVariant(() => ctx.value, () => ({ onCollection: false, onTrack: true }), () => 'profile'))
      await vi.waitFor(() => expect(readBackgroundVariant).toHaveBeenLastCalledWith(ctx.value.trackArtwork, true, ctx.value.trackLabel))
      ctx.value.trackLabel = { ...ctx.value.trackLabel, entity_id: 'two', title: 'Track two' }
      await vi.waitFor(() => expect(readBackgroundVariant).toHaveBeenLastCalledWith(ctx.value.trackArtwork, true, ctx.value.trackLabel))
      expect(readBackgroundVariant).toHaveBeenCalledTimes(2)
    } finally { scope.stop() }
  })

  it('drops old results when the track or context preference changes', async () => {
    const ctx = ref({ trackArtwork: 'data:image/png;base64,first', isPlaying: true, trackDownloaded: true })
    const settings = ref({ onCollection: false, onTrack: false })
    const owner = ref('profile')
    let finish: (value: string) => void = () => {}
    vi.mocked(readBackgroundVariant).mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
    const scope = effectScope()
    const variant = scope.run(() => useSharedBackgroundVariant(() => ctx.value, () => settings.value, () => owner.value))!
    expect(readBackgroundVariant).not.toHaveBeenCalled()
    settings.value.onTrack = true
    await nextTick()
    expect(readBackgroundVariant).toHaveBeenCalledWith(ctx.value.trackArtwork, true)
    settings.value.onTrack = false
    await nextTick()
    finish('old')
    await nextTick()
    expect(variant.improved.value).toBeUndefined()
    scope.stop()
  })

  it('uses one default when no artwork qualifies and allows disabling contextual replacement', () => {
    const prefs = createBackgroundPreferences()
    expect(prefs.settings.value).toEqual({ onTrack: true, onCollection: true })
    expect(resolveBackgroundCandidates(undefined, null, 'default')).toEqual(['default'])
    expect(prefs.updateSetting('onCollection', false)).toBe(true)
    expect(prefs.updateSetting('onTrack', true)).toBe(true)
    expect(resolveBackgroundCandidates(undefined, 'custom', 'default')).toEqual(['custom', 'default'])
    expect(createBackgroundPreferences().settings.value).toEqual({ onTrack: true, onCollection: false })
  })

  it('keeps the static wallpaper while the preferred artwork is pending, then displays the ready variant', async () => {
    vi.useFakeTimers()
    const ctx = ref({ collectionArtwork: 'data:image/png;base64,album', trackArtwork: 'data:image/png;base64,track', isPlaying: true })
    const settings = ref({ ...both })
    vi.mocked(readBackgroundVariant).mockResolvedValueOnce(null).mockResolvedValueOnce('enhanced-album').mockResolvedValueOnce('enhanced-track')
    const scope = effectScope()
    try {
      const variant = scope.run(() => useSharedBackgroundVariant(() => ctx.value, () => settings.value, () => 'profile'))!
      await nextTick()
      expect(readBackgroundVariant).toHaveBeenCalledWith(ctx.value.collectionArtwork, false)
      expect(resolveBackgroundCandidates(variant.improved.value, 'custom', 'default')).toEqual(['custom', 'default'])
      await vi.advanceTimersByTimeAsync(5000)
      expect(resolveBackgroundCandidates(variant.improved.value, 'custom', 'default')).toEqual(['enhanced-album', 'custom', 'default'])
      settings.value.onCollection = false
      await nextTick()
      expect(resolveBackgroundCandidates(variant.improved.value, null, 'default')).toEqual(['default'])
      await nextTick()
      expect(readBackgroundVariant).toHaveBeenLastCalledWith(ctx.value.trackArtwork, false)
      expect(resolveBackgroundCandidates(variant.improved.value, null, 'default')).toEqual(['enhanced-track', 'default'])
      expect(resolveBackgroundCandidates('default', 'default', 'default')).toEqual(['default'])
    } finally {
      scope.stop()
      vi.useRealTimers()
    }
  })

  it('retains only a ready variant for the same refreshing playlist', async () => {
    const ctx = ref({
      collectionKey: 'playlist-a:auto',
      collectionArtwork: 'data:image/png;base64,first' as string | undefined,
      collectionArtworkPending: false,
      trackArtwork: 'data:image/png;base64,playing',
      isPlaying: true,
    })
    const settings = ref({ ...both })
    const owner = ref('profile')
    let finish: (value: string) => void = () => {}
    vi.mocked(readBackgroundVariant).mockResolvedValueOnce('ready-a')
      .mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
      .mockResolvedValueOnce('ready-b')
    const scope = effectScope()
    try {
      const variant = scope.run(() => useSharedBackgroundVariant(() => ctx.value, () => settings.value, () => owner.value))!
      await vi.waitFor(() => expect(variant.improved.value).toBe('ready-a'))
      ctx.value = { ...ctx.value, collectionArtwork: undefined, collectionArtworkPending: true }
      await nextTick()
      expect(variant.improved.value).toBe('ready-a')
      expect(readBackgroundVariant).toHaveBeenCalledTimes(1)
      ctx.value = { ...ctx.value, collectionArtwork: 'data:image/png;base64,refreshed', collectionArtworkPending: false }
      await nextTick()
      expect(variant.improved.value).toBe('ready-a')
      // Navigation to a different playlist invalidates the old ready result,
      // and the prior asynchronously resolved request cannot overwrite it.
      ctx.value = { ...ctx.value, collectionKey: 'playlist-b:auto', collectionArtwork: 'data:image/png;base64,b' }
      expect(variant.improved.value).toBeUndefined()
      await nextTick()
      finish('late-a')
      await vi.waitFor(() => expect(variant.improved.value).toBe('ready-b'))
      settings.value.onCollection = false
      settings.value.onTrack = false
      await nextTick()
      expect(variant.improved.value).toBeUndefined()
    } finally {
      scope.stop()
    }
  })

  it('does not flash static wallpaper when an already ready track becomes pinned', async () => {
    const ctx = ref({ trackArtwork: 'data:image/png;base64,track', isPlaying: true, trackDownloaded: false })
    const owner = ref('profile')
    let finish: (value: string) => void = () => {}
    vi.mocked(readBackgroundVariant).mockResolvedValue(null).mockResolvedValueOnce('ready-track')
      .mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
    const scope = effectScope()
    try {
      const variant = scope.run(() => useSharedBackgroundVariant(() => ctx.value, () => both, () => owner.value))!
      await vi.waitFor(() => expect(variant.improved.value).toBe('ready-track'))
      ctx.value.trackDownloaded = true
      await nextTick()
      expect(variant.improved.value).toBe('ready-track')
      expect(readBackgroundVariant).toHaveBeenLastCalledWith(ctx.value.trackArtwork, true)
      owner.value = 'other-profile'
      await nextTick()
      finish('old-profile')
      await nextTick()
      expect(variant.improved.value).toBeUndefined()
    } finally {
      scope.stop()
    }
  })

  it('restores image using device storage without storing its bytes in web preferences', async () => {
    const image = 'data:image/jpeg;base64,d2FsbHBhcGVy'
    vi.mocked(readAmbientBackground).mockResolvedValue(image)
    const prefs = createBackgroundPreferences()
    await prefs.load()
    expect(prefs.customImage.value).toBe(image)
    const file = new File(['image'], 'wallpaper.png', { type: 'image/png' })
    vi.mocked(saveAmbientBackground).mockResolvedValue('new')
    await prefs.upload(file)
    expect(saveAmbientBackground).toHaveBeenCalledWith(file)
    expect(prefs.customImage.value).toBe('new')
    expect(localStorage.length).toBe(0)
    vi.mocked(saveAmbientBackground).mockRejectedValueOnce('BACKGROUND_INVALID_IMAGE')
    await expect(prefs.upload(file)).rejects.toBe('BACKGROUND_INVALID_IMAGE')
    expect(prefs.customImage.value).toBe('new')
    expect(prefs.busy.value).toBe(false)
    await prefs.reset()
    expect(clearAmbientBackground).toHaveBeenCalledOnce()
    expect(prefs.customImage.value).toBeNull()
    expect(prefs.settings.value).toEqual({ onTrack: false, onCollection: false })
    expect(createBackgroundPreferences().settings.value).toEqual(prefs.settings.value)
    expect(resolveBackgroundCandidates(undefined, null, 'default')).toEqual(['default'])
  })

  it('returns the built-in wallpaper even without a custom file', async () => {
    const prefs = createBackgroundPreferences()
    await prefs.load()
    await prefs.reset()
    expect(prefs.settings.value).toEqual({ onTrack: false, onCollection: false })
    expect(resolveBackgroundCandidates(undefined, null, 'default')).toEqual(['default'])
  })

  it('uses default settings on invalid stored data or inaccessible image storage', async () => {
    localStorage.setItem('meowwave.ambient-background', '{"onTrack":"true","onCollection":1}')
    vi.mocked(readAmbientBackground).mockRejectedValue('unavailable')
    const prefs = createBackgroundPreferences()
    await prefs.load()
    expect(prefs.settings.value).toEqual({ onTrack: true, onCollection: true })
    expect(prefs.customImage.value).toBeNull()
  })
})
