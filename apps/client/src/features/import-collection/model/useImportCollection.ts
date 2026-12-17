import type { ImportErrorCode, ImportFormat, ImportPreview, ImportRow, ImportRowOrigin, ImportWarningCode } from './types'
import { computed, ref } from 'vue'
import { pickCollectionFile } from '../../../shared/platform'
import { matchKey } from './normalize'
import { decodeCollectionText, MAX_IMPORT_BYTES, MAX_IMPORT_ROWS, parseCollection, toImportRows } from './parsers'
import { stableHash } from './stable-hash'

function decodeBase64(value: string): Uint8Array | null {
  try {
    const binary = atob(value)
    const bytes = new Uint8Array(binary.length)
    for (let i = 0; i < binary.length; i++)
      bytes[i] = binary.charCodeAt(i)
    return bytes
  }
  catch {
    return null
  }
}

export function useImportCollection() {
  const rows = ref<ImportRow[]>([])
  const format = ref<ImportFormat | null>(null)
  const fileName = ref('')
  const encoding = ref('')
  const warnings = ref<ImportWarningCode[]>([])
  const error = ref<ImportErrorCode | null>(null)
  const busy = ref(false)

  function appendParsedText(name: string, text: string, origin: ImportRowOrigin, chosenEncoding: string) {
    const outcome = parseCollection(name, text)
    if (outcome.errorCode) {
      error.value = outcome.errorCode
      return
    }
    if (outcome.format === null) {
      error.value = 'IMPORT_NOT_A_PLAYLIST'
      return
    }
    const skipped = outcome.entries.filter(entry => entry.skipped).length
    const parsed = toImportRows(outcome.entries.filter(entry => !entry.skipped), origin, rows.value.length)
    if (!parsed.length) {
      error.value = 'IMPORT_EMPTY'
      return
    }
    if (rows.value.length + parsed.length > MAX_IMPORT_ROWS) {
      error.value = 'IMPORT_TOO_MANY_LINES'
      return
    }
    error.value = null
    if (rows.value.length === 0) {
      format.value = outcome.format
      fileName.value = name
      encoding.value = chosenEncoding
    }
    if (skipped > 0 && !warnings.value.includes('IMPORT_SKIPPED_ROWS'))
      warnings.value = [...warnings.value, 'IMPORT_SKIPPED_ROWS']
    rows.value = [...rows.value, ...parsed]
  }

  function importBytes(name: string, bytes: Uint8Array) {
    if (bytes.length > MAX_IMPORT_BYTES) {
      error.value = 'IMPORT_FILE_TOO_LARGE'
      return
    }
    const decoded = decodeCollectionText(name, bytes)
    if (!decoded) {
      error.value = 'IMPORT_ENCODING_UNKNOWN'
      return
    }
    appendParsedText(name, decoded.text, 'file', decoded.encoding)
  }

  async function dropFiles(files: File[]) {
    if (busy.value || !files.length)
      return
    if (files.length !== 1) {
      error.value = 'IMPORT_MULTIPLE_FILES'
      return
    }
    const file = files[0]
    if (file.size > MAX_IMPORT_BYTES) {
      error.value = 'IMPORT_FILE_TOO_LARGE'
      return
    }
    busy.value = true
    try {
      const bytes = await new Promise<ArrayBuffer>((resolve, reject) => {
        const reader = new FileReader()
        reader.onload = () => {
          if (reader.result !== null && typeof reader.result !== 'string')
            resolve(reader.result)
          else
            reject(new Error('IMPORT_ENCODING_UNKNOWN'))
        }
        reader.onerror = () => reject(new Error('IMPORT_ENCODING_UNKNOWN'))
        reader.onabort = () => reject(new Error('IMPORT_ENCODING_UNKNOWN'))
        reader.readAsArrayBuffer(file)
      })
      importBytes(file.name, new Uint8Array(bytes))
    }
    catch {
      error.value = 'IMPORT_ENCODING_UNKNOWN'
    }
    finally {
      busy.value = false
    }
  }

  async function pickFile() {
    if (busy.value)
      return
    busy.value = true
    try {
      const picked = await pickCollectionFile()
      if (!picked)
        return
      const bytes = decodeBase64(picked.contents_base64)
      if (!bytes) {
        error.value = 'IMPORT_ENCODING_UNKNOWN'
        return
      }
      importBytes(picked.file_name, bytes)
    }
    catch (reason) {
      error.value = reason === 'COLLECTION_FILE_TOO_LARGE' ? 'IMPORT_FILE_TOO_LARGE' : 'IMPORT_NOT_A_PLAYLIST'
    }
    finally {
      busy.value = false
    }
  }

  function addText(text: string) {
    if (!text.trim())
      return
    if (new TextEncoder().encode(text).length > MAX_IMPORT_BYTES) {
      error.value = 'IMPORT_FILE_TOO_LARGE'
      return
    }
    appendParsedText('pasted', text, 'text', 'utf-8')
  }

  function removeRow(id: string) {
    rows.value = rows.value.filter(row => row.id !== id)
  }

  function clear() {
    rows.value = []
    format.value = null
    fileName.value = ''
    encoding.value = ''
    warnings.value = []
    error.value = null
  }

  const preview = computed<ImportPreview | null>(() => {
    if (rows.value.length === 0 || format.value === null)
      return null
    const seen = new Set<string>()
    const duplicateIds: string[] = []
    for (const row of rows.value) {
      const key = row.providerRef ?? (row.isrc
        ? `${row.isrc}\u0000${row.versionKind ?? ''}\u0000${row.durationMs ?? ''}\u0000${matchKey(row.title, row.artists)}`
        : matchKey(row.title, row.artists))
      if (seen.has(key))
        duplicateIds.push(row.id)
      else
        seen.add(key)
    }
    const checksum = stableHash(rows.value
      .map(row => `${row.title}\u0001${row.artists.join('\u0002')}\u0001${row.durationMs ?? ''}\u0001${row.providerRef ?? ''}${row.isrc || row.versionKind ? `\u0001${row.isrc ?? ''}\u0001${row.versionKind ?? ''}` : ''}`)
      .join('\u0003'))
    return {
      fileName: fileName.value,
      format: format.value,
      checksum,
      encoding: encoding.value,
      warnings: warnings.value,
      rows: rows.value,
      duplicateIds,
      unavailableIds: rows.value.filter(row => row.pathOutsideRoot).map(row => row.id),
    }
  })

  return { preview, error, busy, pickFile, dropFiles, addText, removeRow, clear }
}
