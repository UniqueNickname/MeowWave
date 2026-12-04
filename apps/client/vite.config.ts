import vue from '@vitejs/plugin-vue'
import { defineConfig } from 'vitest/config'

export default defineConfig({
  plugins: [vue()],
  build: { assetsInlineLimit: 0 },
  server: { host: '127.0.0.1', port: 1420, strictPort: true },
  test: { environment: 'jsdom' },
})
