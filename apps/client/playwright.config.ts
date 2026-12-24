import { env } from 'node:process'
import { defineConfig } from '@playwright/test'

// Tests exercise the Vue app over loopback; the tauri.localhost dev origin
// only matters for the Tauri challenge overlay, and the TUN resolver makes
// it flaky for Chromium here.
const url = 'http://127.0.0.1'
// The dev server binds every IPv4 interface; readiness must be probed over
// loopback because the TUN resolver drops Node connections to tauri.localhost.
const readyUrl = 'http://127.0.0.1'
const android = env.MEOWWAVE_E2E_ANDROID === '1'
export default defineConfig({
  testDir: './e2e',
  ...(android ? { testMatch: '**/android-*.spec.ts' } : { testIgnore: '**/android-*.spec.ts' }),
  timeout: 15_000,
  forbidOnly: !!env.CI,
  use: {
    baseURL: url,
    locale: 'en-US',
    launchOptions: env.MEOWWAVE_E2E_CHROMIUM ? { executablePath: env.MEOWWAVE_E2E_CHROMIUM } : {},
    trace: 'retain-on-failure',
  },
  webServer: { command: android ? 'npm run dev:android' : 'npm run dev', url: readyUrl, reuseExistingServer: false, timeout: 30_000 },
})
