import { Buffer } from 'node:buffer'
import { mkdirSync, mkdtempSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { performance } from 'node:perf_hooks'
import { env, version } from 'node:process'
import { DatabaseSync } from 'node:sqlite'
import { chromium } from '@playwright/test'

// Opt-in frontend measurement against Vite preview, not a native Windows test.
const origin = 'http://127.0.0.1:1421'
const counts = [1000, 5000, 10000]
const id = number => `00000000-0000-4000-8000-${String(number).padStart(12, '0')}`
const median = values => Math.round(values.toSorted((a, b) => a - b)[Math.floor(values.length / 2)])

function silentWav() {
  const samples = 800
  const dataBytes = samples * 2
  const wav = Buffer.alloc(44 + dataBytes)
  wav.write('RIFF')
  wav.writeUInt32LE(wav.length - 8, 4)
  wav.write('WAVEfmt ', 8)
  wav.writeUInt32LE(16, 16)
  wav.writeUInt16LE(1, 20)
  wav.writeUInt16LE(1, 22)
  wav.writeUInt32LE(8000, 24)
  wav.writeUInt32LE(16000, 28)
  wav.writeUInt16LE(2, 32)
  wav.writeUInt16LE(16, 34)
  wav.write('data', 36)
  wav.writeUInt32LE(dataBytes, 40)
  return wav
}

function seed(dir, total) {
  const wav = silentWav()
  mkdirSync(dir)
  const db = new DatabaseSync(join(dir, 'inventory.sqlite'))
  db.exec('CREATE TABLE files(id INTEGER PRIMARY KEY, label TEXT NOT NULL, size INTEGER NOT NULL); BEGIN')
  const insert = db.prepare('INSERT INTO files VALUES (?,?,?)')
  for (let i = 0; i < total; i++) {
    insert.run(i, `Fixture track ${i}`, wav.length)
    writeFileSync(join(dir, `${i}.wav`), wav)
  }
  db.exec('COMMIT')
  return db
}

function fixtureIpc(db, dir, total, samples) {
  const select = db.prepare('SELECT id,label,size FROM files ORDER BY id LIMIT ?')
  const revision = 'fixed-fixture'
  return (name, args = {}) => {
    switch (name) {
      case 'native_runtime': return {
        platform: 'windows', architecture: 'x86_64', version: 'audit-fixture',
        capabilities: { downloads: true, secure_credentials: true },
      }
      case 'auth_profile': return { id: id(10001), username: 'Fixture', role: 'user', status: 'active', version: 1 }
      case 'download_inventory_snapshot': {
        if (args.reconcile) {
          samples.reconcile++
          const unavailable_ids = select.all(-1).flatMap(({ id: row, size }) =>
            statSync(join(dir, `${row}.wav`), { throwIfNoEntry: false })?.size === size ? [] : [id(row)])
          return { revision, unavailable_ids }
        }
        if (args.knownRevision === revision) return { revision }
        const start = performance.now()
        const items = select.all(args.preview ? 40 : -1).map(({ id: row, label, size }) => ({
          recording_id: id(row), title: label, size_bytes: size, duration_ms: 100, album: `Fixture album ${Math.floor(row / 20)}`,
        }))
        if (args.preview) {
          samples.preview++
          return { revision, items, preview_total: total }
        }
        samples.full++
        samples.sql.push(performance.now() - start)
        return { revision, items }
      }
      case 'download_inventory_revision': return revision
      case 'catalog_page':
      case 'playlist_page':
      case 'recommendation_cached':
      case 'recommendations': return { items: [], next_cursor: null, has_more: false }
      case 'download_queue':
      case 'download_queue_status': return []
      case 'import_jobs': return { scope: 'fixture', jobs: [] }
      case 'plugin:event|listen': return 1
      default: return null
    }
  }
}

async function measure(browser, db, dir, total) {
  const context = await browser.newContext({ viewport: { width: 1280, height: 800 }, locale: 'en-US' })
  try {
    const page = await context.newPage()
    const samples = { full: 0, preview: 0, reconcile: 0, sql: [] }
    await page.exposeFunction('fixtureIpc', fixtureIpc(db, dir, total, samples))
    await page.addInitScript(() => {
      window.isTauri = true
      window.__TAURI_INTERNALS__ = { invoke: window.fixtureIpc, transformCallback: () => 1 }
    })
    const rows = page.locator('#download-saved-list > li')
    const coldStarted = performance.now()
    await page.goto(`${origin}/#/downloads`)
    await rows.first().waitFor()
    const cold = performance.now() - coldStarted

    // Full inventory publishes independently of the route; wait before returning.
    for (let tries = 0; samples.full === 0 && tries < 100; tries++) {
      await new Promise(resolve => setTimeout(resolve, 20))
    }
    if (samples.full !== 1) throw new Error('Expected exactly one full inventory response')
    await page.evaluate(() => { location.hash = '#/library' })
    await rows.first().waitFor({ state: 'detached' })
    const warmStarted = performance.now()
    await page.evaluate(() => { location.hash = '#/downloads' })
    await rows.first().waitFor()
    return { cold, warm: performance.now() - warmStarted, rows: await rows.count(), ...samples }
  } finally {
    await context.close()
  }
}

const browser = await chromium.launch(env.MEOWWAVE_E2E_CHROMIUM ? { executablePath: env.MEOWWAVE_E2E_CHROMIUM } : {})
const root = mkdtempSync(join(tmpdir(), 'meowwave-download-bench-'))
try {
  for (const total of counts) {
    const dir = join(root, String(total))
    const db = seed(dir, total)
    try {
      const results = []
      for (let trial = 0; trial < 3; trial++) results.push(await measure(browser, db, dir, total))
      const values = key => results.map(sample => sample[key])
      console.log(JSON.stringify({
        total, browser: browser.version(), node: version,
        cold_ms: median(values('cold')), warm_ms: median(values('warm')), rows: Math.max(...values('rows')),
        full: values('full'), preview: values('preview'), reconcile: values('reconcile'),
        fixture_sql_ms: median(values('sql').flat()),
      }))
    } finally {
      db.close()
    }
  }
} finally {
  await browser.close()
  rmSync(root, { recursive: true, force: true })
}
