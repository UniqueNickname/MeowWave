import type { SourceAction, SourcePolicies, SourcePolicyId, SourceSettingsRow } from '../../../shared/platform'

export const actions = ['playback', 'download'] as const

export function supportsChoice(row: SourceSettingsRow, action: SourceAction): boolean {
  if (row.definition.id === 'spotidownloader') return action === 'download' && row.definition.windows.includes('download')
  return row.definition.source !== null
    && row.definition.windows.includes(action === 'playback' ? 'stream' : 'download')
}

export function choice(policy: SourcePolicies, provider: SourcePolicyId, action: SourceAction) {
  return policy[action][provider] ?? { enabled: provider !== 'spotidownloader', priority: null }
}

export function orderedProviders(rows: SourceSettingsRow[], policy: SourcePolicies, action: SourceAction): SourcePolicyId[] {
  return rows.flatMap(row => supportsChoice(row, action) ? [row.definition.id as SourcePolicyId] : [])
    .sort((a, b) => (choice(policy, a, action).priority ?? 256) - (choice(policy, b, action).priority ?? 256))
}

export function moveSource(rows: SourceSettingsRow[], policy: SourcePolicies, action: SourceAction, provider: SourcePolicyId, offset: -1 | 1): SourcePolicies {
  const order = orderedProviders(rows, policy, action)
  const index = order.indexOf(provider)
  const destination = index + offset
  if (index < 0 || destination < 0 || destination >= order.length) return policy
  order.splice(index, 1)
  order.splice(destination, 0, provider)
  return {
    ...policy,
    [action]: { ...policy[action], ...Object.fromEntries(order.map((source, priority) => [
      source, { ...choice(policy, source, action), priority },
    ])) },
  }
}
