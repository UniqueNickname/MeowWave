import type { Messages } from '../../../shared/i18n'

export function discoveryErrorMessage(reason: unknown): keyof Messages {
  switch (reason instanceof Error ? reason.message : reason) {
    case 'PROVIDER_UNAVAILABLE': return 'musicProviderUnavailable'
    case 'YT_DLP_MISSING': return 'musicProviderMissing'
    case 'PROVIDER_TIMEOUT': return 'musicProviderTimeout'
    case 'DISCOVERY_BUSY': return 'musicProviderBusy'
    default: return 'musicSearchFailed'
  }
}
