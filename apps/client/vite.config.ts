import vue from '@vitejs/plugin-vue'
import { configDefaults, defineConfig } from 'vitest/config'

export default defineConfig(({ mode }) => ({
  plugins: [
    vue(),
    ...(mode === 'android' ? [{
      name: 'meowwave-android-entry',
      transformIndexHtml: {
        order: 'pre' as const,
        handler: (html: string) => html.replace('/src/app/main.ts', '/src/app/android-main.ts'),
      },
    }] : []),
  ],
  build: {
    assetsInlineLimit: 0,
    // Android 10 can ship WebView 74 even if the device has never updated it.
    // Keep the desktop default target while transpiling the Android bundle.
    ...(mode === 'android' ? { target: 'chrome74', cssTarget: 'chrome74' } : {}),
  },
  server: { host: '127.0.0.1', port: 1420, strictPort: true },
  test: { environment: 'jsdom', exclude: [...configDefaults.exclude, 'e2e/**', 'scripts/**'] },
}))
