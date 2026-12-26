import { onBeforeUnmount, readonly, ref } from 'vue'

const maximumBytes = 12 * 1024 * 1024
const databaseName = 'meowwave.android.appearance'
const storeName = 'backgrounds'

function openDatabase(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open(databaseName, 1)
    request.onupgradeneeded = () => request.result.createObjectStore(storeName)
    request.onsuccess = () => resolve(request.result)
    request.onerror = () => reject(request.error)
  })
}

async function transaction<T>(mode: IDBTransactionMode, operation: (store: IDBObjectStore) => IDBRequest<T>): Promise<T> {
  const database = await openDatabase()
  try {
    return await new Promise<T>((resolve, reject) => {
      const current = database.transaction(storeName, mode)
      const request = operation(current.objectStore(storeName))
      current.oncomplete = () => resolve(request.result)
      current.onabort = current.onerror = () => reject(current.error)
    })
  }
  finally { database.close() }
}

function dataUrl(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => typeof reader.result === 'string' ? resolve(reader.result) : reject(new Error('BACKGROUND_INVALID'))
    reader.onerror = () => reject(reader.error)
    reader.readAsDataURL(blob)
  })
}

/** Only raster images; do not persist a spoofed or undecodable file. */
export async function decodeAndroidBackground(file: Blob) {
  if (!file.size || file.size > maximumBytes) throw new Error('BACKGROUND_INVALID')
  const header = new Uint8Array(await file.slice(0, 12).arrayBuffer())
  const same = (offset: number, bytes: number[]) => bytes.every((byte, i) => header[offset + i] === byte)
  const type = same(0, [0xFF, 0xD8, 0xFF]) ? 'image/jpeg'
    : same(0, [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]) ? 'image/png'
      : same(0, [0x52, 0x49, 0x46, 0x46]) && same(8, [0x57, 0x45, 0x42, 0x50]) ? 'image/webp' : undefined
  if (!type) throw new Error('BACKGROUND_INVALID')
  const image = new Blob([file], { type })
  const value = await dataUrl(image)
  const trial = new Image()
  trial.src = value
  try { await trial.decode() }
  catch { throw new Error('BACKGROUND_INVALID') }
  if (!trial.naturalWidth || !trial.naturalHeight || trial.naturalWidth * trial.naturalHeight > 32_000_000) throw new Error('BACKGROUND_INVALID')
  return { image, value }
}

/** Local, per-profile wallpaper. IndexedDB stores bytes, not a localStorage-sized data URL. */
export function useAndroidCustomBackground(profile: string) {
  const image = ref<string | null>(null)
  const busy = ref(false)
  const error = ref('')
  let alive = true
  let revision = 0

  async function load() {
    const token = revision
    try {
      const saved = await transaction('readonly', store => store.get(profile))
      if (saved instanceof Blob) {
        const decoded = await decodeAndroidBackground(saved)
        if (alive && token === revision) image.value = decoded.value
      }
    }
    catch {
      // A damaged or inaccessible preference is not a reason to block launch.
    }
  }

  async function upload(file: File) {
    if (busy.value) return
    ++revision
    busy.value = true
    error.value = ''
    try {
      const decoded = await decodeAndroidBackground(file)
      await transaction('readwrite', store => store.put(decoded.image, profile))
      if (alive) image.value = decoded.value
    }
    catch (reason) { if (alive) error.value = reason instanceof Error && reason.message === 'BACKGROUND_INVALID' ? 'background.invalid' : 'background.saveError' }
    finally { if (alive) busy.value = false }
  }

  async function reset() {
    if (busy.value) return false
    ++revision
    busy.value = true
    error.value = ''
    try {
      await transaction('readwrite', store => store.delete(profile))
      if (alive) image.value = null
      return alive
    }
    catch { if (alive) error.value = 'background.saveError'; return false }
    finally { if (alive) busy.value = false }
  }

  void load()
  onBeforeUnmount(() => { alive = false; ++revision })
  return { image: readonly(image), busy: readonly(busy), error: readonly(error), upload, reset }
}
