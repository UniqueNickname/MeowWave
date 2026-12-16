import { readFileSync, writeFileSync } from 'node:fs'
import process from 'node:process'
import { pathToFileURL } from 'node:url'
import ts from 'typescript'
import { scripts, visit, walk } from './check-architecture.mjs'

const manifestList = /\.commands\(&\[([\s\S]*?)\]\)/
const commandListFormat = /^\s*(?:"[a-z][a-z_0-9]*",\s*)+$/
const commandPattern = /"([^"]+)"/g
const clientSource = /\.(?:ts|vue)$/

export function declaredCommands(manifest) {
  const commandList = manifest.match(manifestList)?.[1]
  if (!commandList || !commandListFormat.test(commandList)) {
    throw new Error('Cannot read the Tauri command list from build.rs')
  }
  const names = Array.from(commandList.matchAll(commandPattern), ([, name]) => name)
  if (new Set(names).size !== names.length) throw new Error('Duplicate Tauri command in build.rs')
  return names.sort()
}

export function renderCommands(names) {
  return '// Generated from src-tauri/build.rs. Run npm run generate:ipc.\n'
    + `export type NativeCommand =\n${names.map(name => `  | '${name}'`).join('\n')}\n`
}

function run() {
  const file = 'src/shared/platform/native-commands.generated.ts'
  const commands = declaredCommands(readFileSync('src-tauri/build.rs', 'utf8'))
  const generated = renderCommands(commands)
  if (process.argv.includes('--write')) {
    writeFileSync(file, generated)
    return
  }
  if (readFileSync(file, 'utf8').replaceAll('\r\n', '\n') !== generated) {
    throw new Error('IPC command types drifted from build.rs; run npm run generate:ipc')
  }
  for (const path of walk('src').filter(path => clientSource.test(path))) {
    if (path.replaceAll('\\', '/') === 'src/shared/platform/invoke.ts') continue
    for (const source of scripts(path)) visit(source, node => {
      if ((!ts.isImportDeclaration(node) && !ts.isExportDeclaration(node)) || node.moduleSpecifier?.text !== '@tauri-apps/api/core') return
      const imported = node.importClause?.namedBindings ?? node.exportClause
      if (!imported || !('elements' in imported)
        || imported.elements.some(binding => (binding.propertyName ?? binding.name).text === 'invoke')) {
        throw new Error(`${path}: use the typed native command wrapper, not a raw IPC import/re-export`)
      }
    })
  }
  console.log(`IPC command types match ${commands.length} Tauri declarations`)
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) run()
