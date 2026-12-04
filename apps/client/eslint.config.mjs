import antfu from '@antfu/eslint-config'

export default antfu({
  typescript: true,
  vue: true,
  stylistic: false,
  markdown: false,
  jsonc: false,
  yaml: false,
  ignores: ['src-tauri/**', 'dist/**'],
})
