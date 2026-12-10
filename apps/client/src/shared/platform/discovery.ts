import type { components, operations } from '@meowwave/api-client'
import { invoke } from '@tauri-apps/api/core'

export type DiscoveryArtist = components['schemas']['DiscoveryArtist']
export type DiscoveryAlbum = components['schemas']['DiscoveryAlbum']
export type DiscoveryTrack = components['schemas']['DiscoveryTrack']
export type DiscoveryResult = components['schemas']['DiscoveryResult']
export type DiscoveryRequest = NonNullable<operations['discoverExternalCatalog']['parameters']['query']>

export function discoverCatalog(request: DiscoveryRequest): Promise<DiscoveryResult> {
  return invoke('catalog_discovery', { request })
}
