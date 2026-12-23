import { env } from 'node:process'
import { defineConfig } from '@playwright/test'

const url = 'http://127.0.0.1:1420'
const android = env.MEOWWAVE_E2E_ANDROID === '1'
export default defineConfig({
  testDir: './e2e',
  ...(android ? { testMatch: '**/android-foundation.spec.ts' } : { testIgnore: '**/android-foundation.spec.ts' }),
  timeout: 15_000,
  forbidOnly: !!env.CI,
  use: {
    baseURL: url,
    locale: 'en-US',
    launchOptions: env.MEOWWAVE_E2E_CHROMIUM ? { executablePath: env.MEOWWAVE_E2E_CHROMIUM } : {},
    trace: 'retain-on-failure',
  },
  webServer: { command: android ? 'npm run dev:android' : 'npm run dev', url, reuseExistingServer: false, timeout: 30_000 },
})
