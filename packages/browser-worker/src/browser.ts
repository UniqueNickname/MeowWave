import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { performance } from 'node:perf_hooks'
import type { Browser, BrowserContext } from 'playwright'
import type { Probe } from './protocol.ts'

export const PROBE_URL = 'https://meowwave-worker.invalid/probe'
const PAGE = '<!doctype html><html lang="en"><body><main>meowwave-browser-worker</main><img alt="" src="https://example.invalid/must-not-be-requested"></body></html>'

export function isFixtureRequest(url: string, method: string, resource: string): boolean {
  return method === 'GET' && resource === 'document' && url === PROBE_URL
}

export class Unsupported extends Error {}

export class LocalBrowser {
  private browser?: Browser
  private temp?: string

  async probe(signal: AbortSignal): Promise<Probe> {
    const start = performance.now()
    const reused = this.browser?.isConnected() === true
    if (!reused) {
      await this.close()
      signal.throwIfAborted()
      const playwright = await import('playwright').catch(() => { throw new Unsupported() })
      this.temp = await mkdtemp(join(tmpdir(), 'meowwave-browser-'))
      this.browser = await playwright.chromium.launch({
        headless: true,
        chromiumSandbox: true,
        downloadsPath: this.temp,
        tracesDir: this.temp,
        timeout: 10_000,
        args: ['--disable-background-networking', '--renderer-process-limit=1'],
      }).catch(() => { throw new Unsupported() })
    }
    const browser = this.browser
    if (!browser?.isConnected()) throw new Error('browser disconnected')
    let context: BrowserContext | undefined
    const abort = () => { void context?.close().catch(() => {}) }
    signal.addEventListener('abort', abort, { once: true })
    try {
      signal.throwIfAborted()
      context = await browser.newContext({
        acceptDownloads: false, javaScriptEnabled: false, serviceWorkers: 'block',
        permissions: [], viewport: { width: 800, height: 600 },
      })
      signal.throwIfAborted()
      await context.routeWebSocket('**/*', socket => { void socket.close().catch(() => {}) })
      await context.route('**/*', async (route) => {
        const req = route.request()
        if (!isFixtureRequest(req.url(), req.method(), req.resourceType())) {
          await route.abort('blockedbyclient').catch(() => {})
          return
        }
        await route.fulfill({
          status: 200, contentType: 'text/html',
          headers: { 'content-security-policy': "default-src 'none'; base-uri 'none'; form-action 'none'" },
          body: PAGE,
        }).catch(() => {})
      })
      const page = await context.newPage()
      await page.goto(PROBE_URL, { waitUntil: 'load' })
      const marker = await page.locator('main').textContent()
      if (marker !== 'meowwave-browser-worker') throw new Error('invalid fixture')
      return { marker, browser_reused: reused, elapsed_ms: Math.ceil(performance.now() - start), worker_rss_bytes: process.memoryUsage.rss() }
    } finally {
      signal.removeEventListener('abort', abort)
      await context?.close().catch(() => {})
    }
  }

  async close(): Promise<void> {
    const browser = this.browser
    this.browser = undefined
    const dir = this.temp
    this.temp = undefined
    await browser?.close().catch(() => {})
    if (dir) await rm(dir, { recursive: true, force: true, maxRetries: 3 }).catch(() => {})
  }
}
