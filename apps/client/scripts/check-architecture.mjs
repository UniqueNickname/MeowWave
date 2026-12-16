import { readdirSync, readFileSync, statSync } from 'node:fs'
import { dirname, extname, join, relative, resolve } from 'node:path'
import process from 'node:process'
import { pathToFileURL } from 'node:url'
import { parse } from '@vue/compiler-sfc'
import ts from 'typescript'

export function walk(root) {
  return readdirSync(root, { withFileTypes: true }).flatMap(entry => {
    const path = join(root, entry.name)
    return entry.isDirectory() ? walk(path) : [path]
  }).sort()
}

export function scripts(path, source = readFileSync(path, 'utf8')) {
  if (extname(path) !== '.vue') return [ts.createSourceFile(path, source, ts.ScriptTarget.Latest, true)]
  const { descriptor, errors } = parse(source, { filename: path })
  if (errors.length) throw new Error(`${path}: ${errors.join('; ')}`)
  return [descriptor.script, descriptor.scriptSetup].filter(Boolean).map(block =>
    ts.createSourceFile(`${path}.${block.lang || 'js'}`, block.content, ts.ScriptTarget.Latest, true))
}

export function visit(node, callback) {
  callback(node)
  ts.forEachChild(node, child => visit(child, callback))
}

const layerNames = ['shared', 'entities', 'features', 'widgets', 'pages', 'app']
const sourceFile = /\.[cm]?[jt]sx?$|\.vue$/
// Named first-level platform facades are already consumed as APIs individually.
const platformEntryPoints = new Set([
  'audio.ts', 'catalog.ts', 'discovery.ts', 'downloads.ts', 'imports.ts', 'listening.ts',
  'lyrics-activity.ts', 'music.ts', 'optionalArtwork.ts', 'playbackPriority.ts', 'recommendations.ts',
])
const assetFile = /\.(?:s?css|sass|svg|png|webp|jpg|woff2?)$/

function resolveImport(path, specifier, root) {
  const [name] = specifier.split('?')
  const target = name.startsWith('@/') ? resolve(root, name.slice(2))
    : name.startsWith('/src/') ? resolve(root, name.slice(5))
      : name.startsWith('.') ? resolve(dirname(path), name) : null
  if (!target) return null
  const paths = [target, ...['ts', 'tsx', 'js', 'jsx', 'vue', 'json'].map(ext => `${target}.${ext}`), join(target, 'index.ts')]
  return paths.find(candidate => statSync(candidate, { throwIfNoEntry: false })?.isFile()) ?? target
}

export function architecture(root) {
  const files = walk(root).filter(path => sourceFile.test(path))
  const edges = new Map(files.map(path => [path, new Set()]))
  const problems = []
  const rel = path => relative(root, path).replaceAll('\\', '/')
  for (const from of files) {
    const [layer, slice] = rel(from).split('/')
    if (!layerNames.includes(layer)) problems.push(`UNKNOWN_LAYER ${rel(from)}`)
    for (const source of scripts(from)) visit(source, node => {
      const declared = ts.isImportDeclaration(node) || ts.isExportDeclaration(node)
      const dynamic = ts.isCallExpression(node) && node.expression.kind === ts.SyntaxKind.ImportKeyword
      const typeImport = ts.isImportTypeNode(node) && ts.isLiteralTypeNode(node.argument)
      const spec = declared ? node.moduleSpecifier : dynamic ? node.arguments[0] : typeImport ? node.argument.literal : null
      if (!spec || !ts.isStringLiteralLike(spec)) return
      const to = resolveImport(from, spec.text, root)
      if (!to) return
      const [targetLayer, targetSlice, ...rest] = rel(to).split('/')
      const edge = `${rel(from)} -> ${rel(to)}`
      if (!layerNames.includes(targetLayer)) {
        problems.push(`OUTSIDE_FSD ${edge}`)
        return
      }
      if (!statSync(to, { throwIfNoEntry: false })?.isFile()) {
        problems.push(`UNRESOLVED ${edge}`)
        return
      }
      if (layerNames.indexOf(targetLayer) > layerNames.indexOf(layer)) problems.push(`UPWARD ${edge}`)
      const sameSlice = layer === targetLayer && (layer === 'app' || slice === targetSlice)
      if (!sameSlice && layer === targetLayer && layer !== 'shared') problems.push(`PEER_SLICE ${edge}`)
      const sharedPublic = targetLayer === 'shared' && (assetFile.test(to)
        || (targetSlice === 'platform' && rest.length === 1 && platformEntryPoints.has(rest[0])))
      if (!sameSlice && !sharedPublic && rest.join('/') !== 'index.ts') {
        problems.push(`PUBLIC_API ${edge}`)
      }
      const bindings = ts.isImportDeclaration(node) ? node.importClause?.namedBindings : node.exportClause
      const typeOnly = typeImport || node.isTypeOnly || node.importClause?.isTypeOnly
        || (!node.importClause?.name && bindings && 'elements' in bindings && bindings.elements.length
          && bindings.elements.every(binding => binding.isTypeOnly))
      if (!typeOnly && edges.has(to)) edges.get(from).add(to)
    })
  }
  const finished = new Set()
  const stack = new Set()
  function dfs(path) {
    if (finished.has(path)) return
    if (stack.has(path)) {
      const chain = [...stack]
      problems.push(`CYCLE ${[...chain.slice(chain.indexOf(path)), path].map(rel).join(' -> ')}`)
      return
    }
    stack.add(path)
    for (const next of edges.get(path)) dfs(next)
    stack.delete(path)
    finished.add(path)
  }
  for (const path of files) dfs(path)
  return [...new Set(problems)].sort()
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  const problems = architecture(resolve(process.argv[2] ?? 'src'))
  if (!process.argv[2]) {
    const debt = readFileSync(new URL('./fsd-known-peer-edges.txt', import.meta.url), 'utf8').trim().split(/\r?\n/).filter(Boolean)
    for (const edge of debt) {
      if (edge.startsWith('PEER_SLICE ') && problems.includes(edge)) problems.splice(problems.indexOf(edge), 1)
      else problems.push(`STALE_OR_INVALID_BASELINE ${edge}`)
    }
  }
  if (problems.length) {
    console.error(problems.join('\n'))
    process.exitCode = 1
  } else {
    console.log('FSD layers, public APIs and runtime import graph passed')
  }
}
