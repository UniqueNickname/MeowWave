import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import process from 'node:process'
import { pathToFileURL } from 'node:url'
import { baseCompile } from '@intlify/message-compiler'
import { parse } from '@vue/compiler-sfc'
import ts from 'typescript'
import { scripts, visit, walk } from './check-architecture.mjs'

function messages(path) {
  const source = readFileSync(path, 'utf8')
  const json = ts.parseJsonText(path, source)
  if (json.parseDiagnostics.length) throw new Error(`Invalid JSON in ${path}`)
  const keys = new Map()
  function add(node, prefix = '') {
    if (!ts.isObjectLiteralExpression(node)) throw new Error(`${path}: expected message object at ${prefix}`)
    const seen = new Set()
    for (const field of node.properties) {
      if (!ts.isPropertyAssignment(field) || !ts.isStringLiteral(field.name)) throw new Error(`Invalid locale property in ${path}`)
      const name = field.name.text
      const key = prefix + name
      if (!name || name.includes('.') || seen.has(name)) throw new Error(`${path}: duplicate or invalid key ${key}`)
      seen.add(name)
      if (ts.isObjectLiteralExpression(field.initializer)) add(field.initializer, `${key}.`)
      else if (ts.isStringLiteral(field.initializer) && field.initializer.text.trim()) keys.set(key, field.initializer.text)
      else throw new Error(`${path}: missing or invalid message ${key}`)
    }
  }
  add(json.statements[0]?.expression)
  return keys
}

export function signature(message) {
  const errors = []
  const { ast } = baseCompile(message, { location: false, onError: error => errors.push(error.message) })
  if (errors.length) throw new Error(errors.join('; '))
  const cases = ast.body.type === 1 ? ast.body.cases : [ast.body]
  function params(part) {
    return part.items.flatMap(item => item.type === 4 ? [`name:${item.key}`] : item.type === 5 ? [`list:${item.index}`] : [])
  }
  const fields = [...new Set(cases.flatMap(params))].sort()
  return { fields, variants: cases.length }
}

export function compareMessages(en, ru) {
  const problems = []
  for (const key of new Set([...en.keys(), ...ru.keys()])) {
    if (!en.has(key) || !ru.has(key)) {
      problems.push(`${key}: missing in ${en.has(key) ? 'ru' : 'en'}`)
      continue
    }
    try {
      const a = signature(en.get(key))
      const b = signature(ru.get(key))
      if (a.fields.join() !== b.fields.join()) problems.push(`${key}: interpolation parameters differ`)
      // Locale rules may legitimately use different numbers of branches.
      if ((a.variants > 1) !== (b.variants > 1)) problems.push(`${key}: missing plural forms`)
    } catch (error) {
      problems.push(`${key}: ${error.message}`)
    }
  }
  return problems
}

// Vue's own parser supplies interpolation and directive expressions. Passing them
// through TypeScript also handles conditional branches and optional literal calls.
export function referencedKeys(path, raw) {
  const results = new Set()
  function expression(source) {
    visit(source, node => {
      if (!ts.isCallExpression(node)) return
      const callee = node.expression
      const name = ts.isIdentifier(callee) ? callee.text : ts.isPropertyAccessExpression(callee) ? callee.name.text : ''
      if (name !== 't' && name !== '$t') return
      function keys(input) {
        if (!input) return
        if (ts.isStringLiteralLike(input)) results.add(input.text)
        else if (ts.isConditionalExpression(input)) {
          keys(input.whenTrue)
          keys(input.whenFalse)
        } else if (ts.isParenthesizedExpression(input)) keys(input.expression)
      }
      keys(node.arguments[0])
    })
  }
  for (const source of scripts(path, raw)) expression(source)
  if (path.endsWith('.vue')) {
    const tree = parse(raw, { filename: path }).descriptor.template?.ast
    function template(node) {
      if (!node) return
      if (node.type === 5) template(node.content)
      if (node.type === 4 && !node.isStatic) expression(ts.createSourceFile('template.ts', node.content, ts.ScriptTarget.Latest, true))
      for (const attr of node.props ?? []) if (attr.type === 7) template(attr.exp)
      for (const child of node.children ?? []) template(child)
    }
    template(tree)
  }
  return results
}

const clientSource = /\.(?:ts|vue)$/

function check() {
  const ru = messages('src/shared/i18n/locales/ru/common.json')
  const en = messages('src/shared/i18n/locales/en/common.json')
  const problems = compareMessages(en, ru)
  for (const path of walk('src').filter(path => clientSource.test(path))) {
    for (const key of referencedKeys(path, readFileSync(path, 'utf8'))) {
      if (!en.has(key)) problems.push(`${path}: undefined translation ${key}`)
    }
  }
  if (problems.length) {
    console.error(problems.join('\n'))
    process.exitCode = 1
  } else console.log(`i18n passed for ${en.size} messages across en/ru`)
}
if (import.meta.url === pathToFileURL(resolve(process.argv[1])).href) check()
