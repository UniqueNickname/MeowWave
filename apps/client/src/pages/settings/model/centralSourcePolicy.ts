import type { CentralSourceId, CentralSourceOperation, CentralSourcePolicy, CentralSourceRule, CentralSourceSnapshot } from '../../../shared/platform'

export const centralOperations = ['metadata', 'artwork', 'playback', 'download', 'lyrics'] as const satisfies readonly CentralSourceOperation[]
export type SourceDraft = ReadonlyMap<string, CentralSourceRule>
const key = ({ operation, source }: Pick<CentralSourceRule, 'operation' | 'source'>) => `${operation}:${source}`

export function initializeSourceDraft(snapshot: CentralSourcePolicy): SourceDraft {
  return new Map(snapshot.rules.map(rule => [key(rule), rule]))
}

export function replaceCentralRule(draft: SourceDraft, rule: CentralSourceRule): SourceDraft {
  return new Map(draft).set(key(rule), rule)
}

export function effectiveRows(snapshot: CentralSourcePolicy, draft: SourceDraft, operation: CentralSourceOperation): CentralSourceRule[] {
  return snapshot.effective
    .filter(rule => rule.operation === operation)
    // Audio defaults come from the server. Metadata may also depend on deployment configuration.
    .map(rule => draft.get(key(rule)) ?? (operation === 'playback' || operation === 'download' ? rule : { ...rule, enabled: true }))
    .sort((a, b) => a.priority - b.priority)
}

export function moveCentralSource(snapshot: CentralSourcePolicy, draft: SourceDraft, operation: CentralSourceOperation, source: CentralSourceId, offset: number): SourceDraft {
  const rows = effectiveRows(snapshot, draft, operation)
  const from = rows.findIndex(row => row.source === source)
  const to = from + offset
  if (from < 0 || !Number.isInteger(offset) || offset === 0 || to < 0 || to >= rows.length) return draft
  const [row] = rows.splice(from, 1)
  rows.splice(to, 0, row!)
  const result = new Map(draft)
  rows.forEach((row, priority) => result.set(key(row), { ...row, priority }))
  return result
}

export function saveSourceDraft(snapshot: CentralSourcePolicy, draft: SourceDraft): CentralSourceSnapshot {
  return { version: snapshot.version, rules: [...draft.values()] }
}
