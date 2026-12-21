import type { Messages } from '../../../shared/i18n'

export const reasons: Record<string, keyof Messages> = {
  CRAWLORA_KEY_REQUIRED: 'crawloraKeyRequired',
  CRAWLORA_AUTH_FAILED: 'crawloraAuthFailed',
  CRAWLORA_RATE_LIMITED: 'crawloraRateLimited',
  CRAWLORA_UNAVAILABLE: 'crawloraUnavailable',
  DOWNLOAD_CATALOG_UNAVAILABLE: 'downloadCatalogUnavailable',
  DOWNLOAD_IDENTITY_MISMATCH: 'downloadMismatch',
  DOWNLOAD_SOURCE_REVIEW_REQUIRED: 'downloadSourceReviewRequired',
  EXTERNAL_PROVIDER_AUTHENTICATION_REQUIRED: 'musicProviderAuthenticationRequired',
  DOWNLOAD_TRAILING_SILENCE_NOT_FOUND: 'downloadReviewNoSilence',
  FFMPEG_UNAVAILABLE: 'downloadReviewFfmpegMissing',
  DOWNLOAD_BUSY: 'downloadBusy',
  DOWNLOAD_CANCELED: 'downloadCanceled',
  EXTERNAL_SOURCE_MISSING: 'downloadNoSource',
  EXTERNAL_PROVIDER_UNAVAILABLE: 'downloadProviderUnavailable',
  EXTERNAL_YT_DLP_MISSING: 'musicProviderMissing',
  EXTERNAL_AUDIO_UNAVAILABLE: 'musicPlaybackUnavailable',
  AUDIO_FORMAT_UNSUPPORTED: 'audioFormatUnsupported',
  AUDIO_LINK_STORAGE_UNAVAILABLE: 'audioLinkStorageUnavailable',
  AUDIO_PROFILE_UNAVAILABLE: 'audioProfileUnavailable',
  SERVER_UNREACHABLE: 'downloadServerUnavailable',
}
