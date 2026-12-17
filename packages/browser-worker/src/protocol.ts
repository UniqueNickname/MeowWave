export const MAX_FRAME = 4_096
const ID = /^[A-Za-z0-9_-]{1,48}$/
export type Request = { version: 1; id: string; op: 'probe'; timeout_ms: number }
  | { version: 1; id: string; op: 'cancel' }
export type Failure = 'invalid_request' | 'busy' | 'unsupported' | 'timeout' | 'cancelled' | 'browser_failed'
export type Probe = { marker: string; browser_reused: boolean; elapsed_ms: number; worker_rss_bytes: number }
export type Reply = { version: 1; id: string | null; ok: false; error: Failure }
  | { version: 1; id: string; ok: true; result: Probe }

export function parseFrame(line: Buffer): Request | undefined {
  try {
    const data: unknown = JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(line))
    if (!data || typeof data !== 'object' || Array.isArray(data)) return undefined
    const value = data as Record<string, unknown>
    if (value.version !== 1 || typeof value.id !== 'string' || !ID.test(value.id)) return undefined
    const keys = Object.keys(value).sort().join(',')
    if (value.op === 'cancel' && keys === 'id,op,version') return { version: 1, id: value.id, op: 'cancel' }
    if (value.op === 'probe' && keys === 'id,op,timeout_ms,version'
      && typeof value.timeout_ms === 'number' && Number.isInteger(value.timeout_ms)
      && value.timeout_ms >= 1 && value.timeout_ms <= 30_000) {
      return { version: 1, id: value.id, op: 'probe', timeout_ms: value.timeout_ms }
    }
  } catch { /* Malformed or non-UTF-8 input. */ }
  return undefined
}
