import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import process from 'node:process'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { compareMessages, referencedKeys } from './check-i18n.mjs'
import { declaredCommands, renderCommands } from './check-ipc.mjs'

const deepImport = /PUBLIC_API features\/sample\/Card.vue -> entities\/demo\/private.ts/
const peerImport = /PEER_SLICE features\/sample\/Card.vue -> features\/peer\/index.ts/
const upwardImport = /UPWARD entities\/demo\/private.ts -> features\/sample\/index.ts/
const dynamicPeerImport = /PEER_SLICE features\/sample\/dynamic.ts -> features\/dynamic-peer\/index.ts/
const typePeerImport = /PEER_SLICE features\/sample\/contract.ts -> features\/type-peer\/index.ts/
const cycle = /CYCLE /
const validProfile = /'auth_profile'/
const validLogout = /'auth_logout'/
const duplicateCommand = /Duplicate Tauri command/

test('FSD CLI rejects a Vue alias deep import, upward edges, all peer imports and a runtime cycle without a baseline', (t) => {
  const fixture = mkdtempSync(join(tmpdir(), 'meowwave-fsd-'))
  const root = join(fixture, 'src')
  t.after(() => rmSync(fixture, { force: true, recursive: true }))
  const files = {
    'features/sample/index.ts': 'export { default } from "./Card.vue"',
    'features/sample/Card.vue': '<script setup lang="ts">import a from "@/entities/demo/private"; import b from "../peer"; import "../sample/index";</script>',
    'features/peer/index.ts': 'export default 0',
    'features/sample/dynamic.ts': 'export const load = () => import("../dynamic-peer")',
    'features/dynamic-peer/index.ts': 'export default 1',
    'features/sample/contract.ts': 'import type { Value } from "../type-peer"; export type Model = Value',
    'features/type-peer/index.ts': 'export type Value = string',
    'entities/demo/private.ts': 'import "../../features/sample"; export default 1',
    'entities/demo/index.ts': 'export { default } from "./private";',
  }
  for (const [path, content] of Object.entries(files)) {
    const file = join(root, path)
    mkdirSync(dirname(file), { recursive: true })
    writeFileSync(file, content)
  }
  const check = () => spawnSync(process.execPath, [fileURLToPath(new URL('./check-architecture.mjs', import.meta.url))], { cwd: fixture, encoding: 'utf8' })
  const invalid = check()
  assert.equal(invalid.status, 1, invalid.stderr)
  assert.match(invalid.stderr, deepImport)
  assert.match(invalid.stderr, peerImport)
  assert.match(invalid.stderr, dynamicPeerImport)
  assert.match(invalid.stderr, typePeerImport)
  assert.match(invalid.stderr, upwardImport)
  assert.match(invalid.stderr, cycle)
  writeFileSync(join(root, 'features/sample/Card.vue'), '<script setup lang="ts">import a from "@/entities/demo";</script>')
  writeFileSync(join(root, 'entities/demo/private.ts'), 'export default 1')
  rmSync(join(root, 'features/sample/dynamic.ts'))
  rmSync(join(root, 'features/sample/contract.ts'))
  const valid = check()
  assert.equal(valid.status, 0, valid.stderr)
})

test('i18n catches interpolation and plural drift and reads both branches of a Vue expression', () => {
  const en = new Map([['count', '{count} item | {count} items'], ['label', 'Hello {name}']])
  const ru = new Map([['count', 'Элементов: {count}'], ['label', 'Привет {user}']])
  assert.deepEqual(compareMessages(en, ru), ['count: missing plural forms', 'label: interpolation parameters differ'])
  const vue = '<template><span :aria-label="t(ready ? \'label\' : \'missing\')">{{ $t(\'count\') }}</span></template>'
  assert.deepEqual([...referencedKeys('Fixture.vue', vue)].sort(), ['count', 'label', 'missing'])
})

test('IPC generation changes when the manifest adds commands and rejects duplicates', () => {
  const commands = (list) => declaredCommands(`build.commands(&[${list}])`)
  const before = renderCommands(commands('"auth_profile",'))
  const after = renderCommands(commands('"auth_profile", "auth_logout",'))
  assert.match(before, validProfile)
  assert.doesNotMatch(before, validLogout)
  assert.match(after, validLogout)
  assert.throws(() => commands('"auth_profile", "auth_profile",'), duplicateCommand)
})
