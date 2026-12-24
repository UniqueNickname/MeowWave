import type { Messages } from '../../../shared/i18n'

export function exhaustedSources(reason: unknown) {
  if (reason instanceof Error) reason = reason.message
  return reason === 'STORAGE_AUDIO_NOT_READY' || reason === 'EXTERNAL_SOURCE_MISSING' || reason === 'EXTERNAL_PROVIDER_UNAVAILABLE'
    || reason === 'EXTERNAL_YT_DLP_MISSING' || reason === 'EXTERNAL_AUDIO_UNAVAILABLE' || reason === 'DOWNLOAD_IDENTITY_MISMATCH'
    || reason === 'EXTERNAL_PROVIDER_AUTHENTICATION_REQUIRED' || reason === 'AUDIO_FORMAT_UNSUPPORTED'
}

export function message(reason: unknown): keyof Messages {
  if (reason instanceof Error) reason = reason.message
  switch (reason) {
    case 'PLAYBACK_SOURCES_BLOCKED': return 'musicPlaybackBlocked'
    case 'EXTERNAL_SOURCE_MISSING': return 'musicSourceMissing'
    case 'EXTERNAL_PROVIDER_UNAVAILABLE': return 'musicProviderUnavailable'
    case 'EXTERNAL_YT_DLP_MISSING': return 'musicProviderMissing'
    case 'EXTERNAL_AUDIO_UNAVAILABLE': return 'musicPlaybackUnavailable'
    case 'EXTERNAL_PROVIDER_AUTHENTICATION_REQUIRED': return 'musicProviderAuthenticationRequired'
    case 'STORAGE_AUDIO_NOT_READY': return 'storageAudioNotReady'
    case 'FILE_MISSING': return 'audioFileUnavailable'
    case 'AUDIO_PROFILE_UNAVAILABLE': return 'audioProfileUnavailable'
    case 'AUDIO_LINK_STORAGE_UNAVAILABLE': return 'audioLinkStorageUnavailable'
    case 'AUDIO_FORMAT_UNSUPPORTED': return 'audioFormatUnsupported'
    case 'SEEK_UNSUPPORTED': return 'audioSeekUnsupported'
    default: return 'audioPlaybackFailed'
  }
}
