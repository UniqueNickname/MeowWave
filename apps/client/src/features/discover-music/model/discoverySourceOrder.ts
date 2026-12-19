import type { ExternalTrack, MusicProvider, SourceAction } from '../../../shared/platform'
import { nativePlaybackSources } from '../../../shared/platform'
import { discoveryProviders, resolveDiscoveryTrack } from './resolveDiscoveryTrack'

type SourcePass = NonNullable<Parameters<typeof resolveDiscoveryTrack>[8]>
type DiscoveryOrder = readonly SourcePass[]
const defaults: readonly MusicProvider[] = ['soundcloud', 'youtube', 'hitmos_fm']

/** Use the profile policy only for automatic audio selection, not user-selected sources. */
export async function readDiscoverySourceOrder(action: SourceAction, sources = nativePlaybackSources): Promise<DiscoveryOrder> {
  const snapshot = await sources.readMusicSources().catch(() => undefined)
  if (!snapshot?.policy?.[action] || snapshot.invalid_policy) return []
  const choices = snapshot.policy[action]
  const advertised = action === 'playback' && snapshot.providers?.some(row => row.definition.source === 'bandcamp')
  const candidates = advertised ? [...defaults, 'bandcamp' as const] : defaults
  const enabled = candidates.filter(provider => choices[provider]?.enabled !== false)
  const priority = (provider: MusicProvider) => choices[provider]?.priority ?? 256
  const group = (providers: readonly MusicProvider[]): SourcePass => ({
    allows: provider => providers.includes(provider),
    providers: [...discoveryProviders, 'bandcamp' as const].filter(surface => providers.includes(surface === 'bandcamp' ? 'bandcamp' : surface === 'soundcloud' ? 'soundcloud' : 'youtube')),
  })
  if (!enabled.length) return []
  if (enabled.every(provider => priority(provider) === 256)) return [group(enabled)]
  // One full pass per ranked provider ensures its aliases, saved hints and
  // fallback queries are exhausted before trying a lower-priority provider.
  return enabled.sort((a, b) => priority(a) - priority(b)).map(provider => group([provider]))
}

type ResolveArgs = Parameters<typeof resolveDiscoveryTrack>
export async function resolveOrderedDiscoveryTrack(
  order: DiscoveryOrder,
  track: ResolveArgs[0],
  accept: ResolveArgs[1],
  current: ResolveArgs[2],
  generation?: ResolveArgs[3],
  searching?: ResolveArgs[4],
  review?: ResolveArgs[5],
  preview?: ResolveArgs[6],
  sources?: ResolveArgs[7],
) {
  let authRequired = false
  const previews: ExternalTrack[] = []
  // A preview at a preferred provider must not beat full audio at the next one.
  async function deferPreview(candidate: ExternalTrack) {
    previews.push(candidate)
    return false
  }
  for (const pass of order) {
    if (!current()) return false
    try {
      if (await resolveDiscoveryTrack(track, accept, current, generation, searching, review, preview && deferPreview, sources, pass)) return true
    } catch (error) {
      if (!(error instanceof Error) || error.message !== 'EXTERNAL_PROVIDER_AUTHENTICATION_REQUIRED') throw error
      authRequired = true
    }
  }
  if (preview && current()) {
    for (const candidate of previews.slice(0, 3)) {
      if (!current()) return false
      if (await preview(candidate).catch(() => false)) return current()
    }
  }
  if (authRequired && current()) throw new Error('EXTERNAL_PROVIDER_AUTHENTICATION_REQUIRED')
  return false
}
