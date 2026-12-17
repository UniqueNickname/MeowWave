export type ImportFormat = 'm3u8' | 'csv' | 'json'

export type ImportRowOrigin = 'file' | 'text'

export interface ImportRow {
  id: string
  position: number
  origin: ImportRowOrigin
  title: string
  artists: string[]
  release?: string
  providerRef?: string
  isrc?: string
  versionKind?: string
  durationMs?: number
  source: string
  pathOutsideRoot: boolean
}

export type ImportErrorCode
  = | 'IMPORT_FILE_TOO_LARGE'
    | 'IMPORT_TOO_MANY_LINES'
    | 'IMPORT_ENCODING_UNKNOWN'
    | 'IMPORT_NOT_A_PLAYLIST'
    | 'IMPORT_EMPTY'
    | 'IMPORT_MULTIPLE_FILES'

export type ImportWarningCode = 'IMPORT_SKIPPED_ROWS'

export interface ImportPreview {
  fileName: string
  format: ImportFormat
  checksum: string
  encoding: string
  warnings: ImportWarningCode[]
  rows: ImportRow[]
  duplicateIds: string[]
  unavailableIds: string[]
}
