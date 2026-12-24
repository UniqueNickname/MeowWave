import type { ExternalTrack, MusicProvider, SourceAction } from '../../../shared/platform'
import { nativePlaybackSources } from '../../../shared/platform'
import { createMusicSearchTrace } from './musicSearchTrace'
import { automaticProviders, resolveDiscoveryTrack, sourceOf } from './resolveDiscoveryTrack'

type SourcePass = NonNullable<Parameters<typeof resolveDiscoveryTrack>[8]>
const defaults = [...new Set(automaticProviders.map(sourceOf))]

/** Native code intersects the current device settings with the server rules for this operation. */
export async function readDiscoverySourceOrder(action: SourceAction, sources = nativePlaybackSources) {
  const snapshot = await sources.readMusicSources(action).catch(() => undefined)
  const choices = snapshot?.invalid_policy ? undefined : snapshot?.policy?.[action]
  const extra = (['bandcamp', 'netease', 'flacora', 'monochrome'] as const).filter(provider => choices?.[provider] !== undefined
    && ((provider === 'flacora' || provider === 'monochrome') ? action === 'download' : true))
  const surfaces = [...automaticProviders, ...extra]
  const candidates = [...defaults, ...extra]
  const reason = (provider: MusicProvider) => {
    if (!choices) return 'local_unavailable' as const
    return snapshot?.skipped?.[provider] ?? (choices[provider]?.enabled === false ? 'local_disabled' as const : undefined)
  }
  const priority = (provider: MusicProvider) => choices?.[provider]?.priority ?? 256
  const enabled = candidates.filter(provider => !reason(provider)).sort((a, b) => priority(a) - priority(b))
  const ranks = [...new Set(enabled.map(priority))]
  const passes: SourcePass[] = ranks.map(rank => {
    const allows = (provider: MusicProvider) => enabled.includes(provider) && priority(provider) === rank
    return { allows, providers: surfaces.filter(surface => allows(sourceOf(surface))) }
  })
  return { passes, reason, action, candidates }
}

type DiscoveryOrder = Awaited<ReturnType<typeof readDiscoverySourceOrder>>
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
  sources: ResolveArgs[7] = nativePlaybackSources,
) {
  const trace = await createMusicSearchTrace(track, sources)
  const attempted = new Set<MusicProvider>()
  const transport: NonNullable<ResolveArgs[7]> = {
    ...sources,
    searchMusic(provider, query, generation, target, titles) {
      attempted.add(sourceOf(provider))
      return sources.searchMusic(provider, query, generation, target, titles, order.action)
    },
  }
  async function finish(accepted: boolean) {
    if (trace) {
      for (const provider of order.candidates) {
        if (attempted.has(provider)) continue
        const reason = order.reason(provider) ?? (!current() ? 'canceled' : accepted ? 'source_selected' : 'not_planned')
        await trace.report({ stage: 'provider_search_skipped', provider, operation: order.action, reason })
      }
    }
    return accepted && current()
  }
  let authRequired = false
  const previews: ExternalTrack[] = []
  // A preview at a preferred provider must not beat full audio at the next one.
  async function deferPreview(candidate: ExternalTrack) {
    previews.push(candidate)
    return false
  }
  for (const pass of order.passes) {
    if (!current()) return finish(false)
    try {
      if (await resolveDiscoveryTrack(track, accept, current, generation, searching, review, preview && deferPreview, transport, pass)) return finish(true)
    } catch (error) {
      if (!(error instanceof Error) || error.message !== 'EXTERNAL_PROVIDER_AUTHENTICATION_REQUIRED') throw error
      authRequired = true
    }
  }
  if (preview && current()) {
    for (const candidate of previews.slice(0, 3)) {
      if (!current()) return finish(false)
      if (await preview(candidate).catch(() => false)) return finish(true)
    }
  }
  await finish(false)
  if (authRequired && current()) throw new Error('EXTERNAL_PROVIDER_AUTHENTICATION_REQUIRED')
  return false
}
