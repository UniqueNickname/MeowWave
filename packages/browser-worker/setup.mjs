import { spawnSync } from 'node:child_process'
import { readdirSync, statSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const cache = fileURLToPath(new URL('./browser-cache/', import.meta.url))
const cli = fileURLToPath(new URL('./node_modules/playwright/cli.js', import.meta.url))
const env = Object.fromEntries([
  'SystemRoot', 'WINDIR', 'PATH', 'HOME', 'USERPROFILE', 'TEMP', 'TMP', 'TMPDIR', 'LOCALAPPDATA',
  'HTTP_PROXY', 'HTTPS_PROXY', 'NO_PROXY', 'http_proxy', 'https_proxy', 'no_proxy', 'NODE_EXTRA_CA_CERTS',
].filter(key => process.env[key]).map(key => [key, process.env[key]]))
const result = spawnSync(process.execPath, [cli, 'install', 'chromium', '--only-shell'], {
  env: { ...env, PLAYWRIGHT_BROWSERS_PATH: cache },
  stdio: 'inherit',
})
process.exitCode = result.status ?? 1
if (process.exitCode === 0) {
  function directoryBytes(root) {
    return readdirSync(root, { withFileTypes: true }).reduce((sum, entry) => {
      const path = join(root, entry.name)
      return sum + (entry.isDirectory() ? directoryBytes(path) : entry.isFile() ? statSync(path).size : 0)
    }, 0)
  }
  console.log('Installed browser cache bytes:', directoryBytes(cache))
}
