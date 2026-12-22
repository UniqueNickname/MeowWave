import type { MetadataCandidate } from './catalog'
import type { DiscoveryTrack } from './discovery'
import { invoke } from './invoke'

export type ImportMetadataSource = 'musicbrainz' | 'deezer' | 'bandcamp' | 'netease' | 'monochrome' | 'khinsider'

export function readImportMetadataConfig() {
  return invoke<{ providers: ImportMetadataSource[]; ai_enabled?: boolean }>('import_metadata_lookup')
}

export async function importMetadataPlan(): Promise<ImportMetadataSource[]> {
  return (await readImportMetadataConfig()).providers
}

export function queryImportMetadata(provider: ImportMetadataSource, title: string, artist: string) {
  return invoke<{
    disabled?: boolean
    partial?: boolean
    recordings?: MetadataCandidate[]
    tracks?: DiscoveryTrack[]
  }>('import_metadata_lookup', { provider, title, artist })
}
