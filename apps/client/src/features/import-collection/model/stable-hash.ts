const FNV_OFFSET_BASIS = 0xCBF29CE484222325n
const FNV_PRIME = 0x100000001B3n
const MASK_64 = 0xFFFFFFFFFFFFFFFFn

// FNV-1a keeps import checksums and per-line ids stable across re-parses without an async digest.
export function stableHash(input: string): string {
  let hash = FNV_OFFSET_BASIS
  for (const character of input.normalize('NFC')) {
    hash = (hash ^ BigInt(character.codePointAt(0)!)) * FNV_PRIME & MASK_64
  }
  return hash.toString(16).padStart(16, '0')
}
