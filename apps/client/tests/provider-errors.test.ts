import { describe, expect, it } from 'vitest'
import { discoveryErrorMessage } from '../src/features/discover-music/model/discoveryErrors'
import { reasons } from '../src/features/manage-downloads/model/downloadFailureReasons'
import { exhaustedSources, message } from '../src/widgets/local-player/model/playbackErrors'

describe('audio provider errors', () => {
  it('distinguishes missing Storage audio from provider errors', () => {
    expect(message('STORAGE_AUDIO_NOT_READY')).toBe('storageAudioNotReady')
    expect(reasons.STORAGE_AUDIO_NOT_READY).toBe('storageAudioNotReady')
    expect(exhaustedSources('STORAGE_AUDIO_NOT_READY')).toBe(true)
  })

  it('does not suggest installing yt-dlp for a denied or unavailable source', () => {
    expect(discoveryErrorMessage(new Error('PROVIDER_UNAVAILABLE'))).toBe('musicProviderUnavailable')
    expect(message('EXTERNAL_PROVIDER_UNAVAILABLE')).toBe('musicProviderUnavailable')
    expect(exhaustedSources('EXTERNAL_PROVIDER_UNAVAILABLE')).toBe(true)
  })

  it('reports a real yt-dlp launch failure and still permits source fallback', () => {
    expect(discoveryErrorMessage('YT_DLP_MISSING')).toBe('musicProviderMissing')
    expect(message(new Error('EXTERNAL_YT_DLP_MISSING'))).toBe('musicProviderMissing')
    expect(exhaustedSources('EXTERNAL_YT_DLP_MISSING')).toBe(true)
  })
})
