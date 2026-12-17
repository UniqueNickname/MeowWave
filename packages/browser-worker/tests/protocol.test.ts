import assert from 'node:assert/strict'
import { test } from 'node:test'
import { once } from 'node:events'
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { isFixtureRequest, PROBE_URL } from '../src/browser.ts'
import { parseFrame, type Reply } from '../src/protocol.ts'

const frame = (value: unknown) => Buffer.from(JSON.stringify(value))
const probe = { version: 1, id: 'probe1', op: 'probe', timeout_ms: 15000 }

test('typed protocol rejects navigation, executable input, bad deadlines, and malformed data', () => {
  assert.deepEqual(parseFrame(frame(probe)), probe)
  for (const value of [
    { ...probe, timeout_ms: 30001 }, { ...probe, id: 'name with spaces' },
    { ...probe, url: PROBE_URL }, { ...probe, script: '42' }, { ...probe, op: 'navigate' },
    { ...probe, version: 2 }, { ...probe, id: 1 }, { ...probe, timeout_ms: -1 },
    ['probe'], null,
  ]) assert.equal(parseFrame(frame(value)), undefined)
  assert.equal(parseFrame(Buffer.from([0xc0, 0xaf])), undefined)
})

test('only the exact built-in fixture may be fulfilled; there is no network pass-through', () => {
  assert.equal(isFixtureRequest(PROBE_URL, 'GET', 'document'), true)
  for (const input of [
    'http://127.0.0.1/probe', 'file:///etc/passwd', 'data:text/plain,probe',
    'https://meowwave-worker.invalid.evil.test/probe', 'https://meowwave-worker.invalid/redirect',
    PROBE_URL + '?other', PROBE_URL.replace('https:', 'http:'),
  ]) assert.equal(isFixtureRequest(input, 'GET', 'document'), false)
  assert.equal(isFixtureRequest(PROBE_URL, 'POST', 'document'), false)
  assert.equal(isFixtureRequest(PROBE_URL, 'GET', 'fetch'), false)
})

const entry = fileURLToPath(new URL('../src/main.ts', import.meta.url))
function launch(idle: string) {
  const child = spawn(process.execPath, [entry], {
    env: { ...process.env, MEOWWAVE_BROWSER_IDLE_MS: idle },
    stdio: ['pipe', 'pipe', 'ignore'],
  })
  const closed = once(child, 'close')
  return { child, closed }
}

test('idle worker exits without launching Chromium and rejects oversized frames', async () => {
  const idle = launch('80')
  const messages: Buffer[] = []
  idle.child.stdout.on('data', chunk => messages.push(chunk))
  assert.deepEqual(await idle.closed, [0, null])
  assert.equal(Buffer.concat(messages).length, 0)
  const bad = launch('1000')
  bad.child.stdin.write('x'.repeat(5000))
  assert.deepEqual(await bad.closed, [1, null])
})

test('real sandboxed probe reuses Chromium, cleans up and never visits a live domain', {
  skip: process.env.MEOWWAVE_TEST_CHROMIUM !== '1', timeout: 40_000,
}, async () => {
  const { child, closed } = launch('1000')
  const rows: Reply[] = []
  let pending = ''
  child.stdout.on('data', chunk => {
    pending += chunk.toString()
    const lines = pending.split('\n')
    pending = lines.pop() ?? ''
    for (const line of lines) rows.push(JSON.parse(line))
    if (rows.length === 1) child.stdin.write(JSON.stringify({ ...probe, id: 'probe2' }) + '\n')
  })
  try {
    child.stdin.write(JSON.stringify(probe) + '\n')
    assert.deepEqual(await closed, [0, null])
    assert.equal(rows.length, 2)
    for (const [index, row] of rows.entries()) {
      assert.equal(row.ok, true, JSON.stringify(row))
      if (row.ok) {
        assert.equal(row.result.marker, 'meowwave-browser-worker')
        assert.equal(row.result.browser_reused, index > 0)
        console.log(JSON.stringify(row.result))
      }
    }
  } finally { child.kill() }
})
