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
  // The Monochrome challenge page only posts the token to tauri.localhost
  // parents, so the dev origin must match it exactly; bind IPv4 because
  // tauri.localhost resolves to an IPv4 address here.
  server: { host: '0.0.0.0', port: 80, strictPort: true },
  test: { environment: 'jsdom', exclude: [...configDefaults.exclude, 'e2e/**', 'scripts/**'] },
}))
