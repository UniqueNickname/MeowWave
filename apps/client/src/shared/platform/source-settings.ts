import type { MusicProvider } from './music'
import { invoke } from './invoke'

export type AudioProviderId = MusicProvider | 'vk_music' | 'spotidownloader'
export type SourcePolicyId = MusicProvider | 'spotidownloader'
export type SourceAction = 'playback' | 'download'
export type SourceCapability = 'search' | 'stream' | 'download' | 'manual'
export type SourceRuntime = 'native' | 'yt_dlp' | 'browser'
export type DomainRole = 'search' | 'descriptor' | 'media' | 'manual_api' | 'connectivity'
export type SourceCoverage = 'partial' | 'unknown'
type ProbeStatus = 'reachable' | 'access_denied' | 'rate_limited' | 'http_error' | 'timeout' | 'network_error'
type SearchError = 'PROVIDER_UNAVAILABLE' | 'PROVIDER_AUTHENTICATION_REQUIRED' | 'PROVIDER_TIMEOUT' | 'PROVIDER_FAILED' | 'INVALID_QUERY' | 'DISCOVERY_BUSY' | 'AUTH_REQUIRED'

export interface SourceChoice {
  enabled: boolean
  priority: number | null
}

export type SourcePolicies = Record<SourceAction, Partial<Record<SourcePolicyId, SourceChoice>>>

export interface DeclaredSourceDomain {
  pattern: string
  role: DomainRole
  admission: 'existing_target' | 'existing_restricted_pattern'
}

export interface ObservedSourceDomain {
  provider: AudioProviderId
  hostname: string
  role: DomainRole
  observed_at_unix_seconds: number
}

export interface SourceDefinition {
  id: AudioProviderId
  display_key: AudioProviderId
  source: MusicProvider | null
  runtime: SourceRuntime
  windows: SourceCapability[]
  storage: SourceCapability[]
  android: SourceCapability[]
  declared_domains: DeclaredSourceDomain[]
  observation_coverage: SourceCoverage
  default_automatic: boolean
}

export interface SourceSettingsRow {
  definition: SourceDefinition
  check_supported: boolean
  last_check: { state: ProbeStatus; checked_at_unix_seconds: number } | null
  last_search_error: SearchError | null
}

export interface SourceSettingsSnapshot {
  scope_token: string
  policy: SourcePolicies
  invalid_policy: boolean
  providers: SourceSettingsRow[]
  observed_domains: ObservedSourceDomain[]
}

export function readMusicSources(): Promise<SourceSettingsSnapshot> {
  return invoke('music_source_settings')
}

export function saveMusicSources(scopeToken: string, policy: SourcePolicies): Promise<SourceSettingsSnapshot> {
  const copy = (choices: SourcePolicies[SourceAction]): SourcePolicies[SourceAction] =>
    Object.fromEntries(Object.entries(choices).map(([source, choice]) => [source, { enabled: choice.enabled, priority: choice.priority }]))
  return invoke('set_music_source_settings', {
    scopeToken,
    policy: { playback: copy(policy.playback), download: copy(policy.download) },
  })
}

export function probeMusicProvider(scopeToken: string, provider: MusicProvider): Promise<SourceSettingsSnapshot> {
  return invoke('probe_music_source_settings', { scopeToken, provider })
}
