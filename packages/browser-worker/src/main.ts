import { LocalBrowser, Unsupported } from './browser.ts'
import { MAX_FRAME, parseFrame, type Failure, type Reply, type Request } from './protocol.ts'

const input = process.stdin
const browser = new LocalBrowser()
const parsed = Number(process.env.MEOWWAVE_BROWSER_IDLE_MS ?? 60_000)
const idleMs = Number.isSafeInteger(parsed) && parsed >= 50 && parsed <= 300_000 ? parsed : 60_000
let active: { id: string; controller: AbortController; promise: Promise<void> } | undefined
let idle: NodeJS.Timeout | undefined
let closing = false
let pending = Buffer.alloc(0)

function reply(message: Reply): void {
  if (closing) return
  const frame = JSON.stringify(message) + '\n'
  if (Buffer.byteLength(frame) > MAX_FRAME || !process.stdout.write(frame)) void shutdown(1)
}

function armIdle(): void {
  clearTimeout(idle)
  if (!active && !closing) idle = setTimeout(() => { void shutdown() }, idleMs)
}

async function shutdown(code = 0): Promise<void> {
  if (closing) return
  closing = true
  clearTimeout(idle)
  active?.controller.abort('cancelled')
  input.destroy()
  const force = setTimeout(() => process.exit(1), 2_000)
  force.unref()
  await active?.promise
  await browser.close()
  clearTimeout(force)
  process.exitCode = code
}

function fail(id: string | null, error: Failure): void { reply({ version: 1, id, ok: false, error }) }

function dispatch(request: Request): void {
  if (request.op === 'cancel') {
    if (active?.id === request.id) active.controller.abort('cancelled')
    else fail(request.id, 'invalid_request')
    return
  }
  if (active) { fail(request.id, 'busy'); return }
  clearTimeout(idle)
  const controller = new AbortController()
  const stop = setTimeout(() => controller.abort('timeout'), request.timeout_ms)
  const promise = browser.probe(controller.signal).then((result) => {
    if (controller.signal.aborted) fail(request.id, controller.signal.reason === 'timeout' ? 'timeout' : 'cancelled')
    else reply({ version: 1, id: request.id, ok: true, result })
  }).catch((error: unknown) => {
    fail(request.id, controller.signal.aborted
      ? controller.signal.reason === 'timeout' ? 'timeout' : 'cancelled'
      : error instanceof Unsupported ? 'unsupported' : 'browser_failed')
  }).finally(() => {
    clearTimeout(stop)
    active = undefined
    armIdle()
  })
  active = { id: request.id, controller, promise }
}

input.on('data', (chunk: Buffer) => {
  let start = 0
  while (start < chunk.length && !closing) {
    const newline = chunk.indexOf(10, start)
    const end = newline < 0 ? chunk.length : newline
    if (pending.length + end - start >= MAX_FRAME) { void shutdown(1); return }
    pending = Buffer.concat([pending, chunk.subarray(start, end)])
    if (newline < 0) return
    const request = parseFrame(pending)
    pending = Buffer.alloc(0)
    if (request) dispatch(request)
    else { fail(null, 'invalid_request'); void shutdown(1); return }
    start = end + 1
  }
})
input.on('end', () => { void shutdown() })
input.on('error', () => { void shutdown(1) })
process.stdout.on('error', () => { void shutdown(1) })
process.on('SIGTERM', () => { void shutdown() })
process.on('SIGINT', () => { void shutdown() })
armIdle()
