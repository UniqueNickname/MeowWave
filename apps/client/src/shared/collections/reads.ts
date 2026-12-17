export class CollectionReadError extends Error {
  readonly kind: 'cancelled' | 'timeout' | 'limit' | 'busy'

  constructor(kind: CollectionReadError['kind'], message: string) {
    super(message)
    this.name = 'CollectionReadError'
    this.kind = kind
  }
}

export function isCollectionLimit(error: unknown) {
  return error instanceof CollectionReadError && error.kind === 'limit'
}

export function cancelledRead() {
  return new CollectionReadError('cancelled', 'Collection request cancelled')
}

export function withReadSignal<T>(pending: Promise<T>, signal: AbortSignal): Promise<T> {
  return new Promise((resolve, reject) => {
    const abort = () => reject(signal.reason ?? cancelledRead())
    if (signal.aborted) abort()
    else signal.addEventListener('abort', abort, { once: true })
    void pending.then(resolve, reject).finally(() => signal.removeEventListener('abort', abort))
  })
}

interface Job {
  key?: string
  controller: AbortController
  promise: Promise<unknown>
  run: () => void
  release: (reason: unknown) => void
  users: number
  started: boolean
  done: boolean
}

interface ReadOptions {
  signal?: AbortSignal
  key?: string
}

/** A slot belongs to the real transport promise, even after all callers leave. */
export function createCollectionReadPool(maxActive = 4, maxWaiting = 24) {
  const waiting: Job[] = []
  const shared = new Map<string, Job>()
  let active = 0

  function unlink(job: Job) {
    if (job.key !== undefined && shared.get(job.key) === job) shared.delete(job.key)
  }
  function pump() {
    while (active < maxActive && waiting.length) {
      const job = waiting.shift()!
      if (job.done) continue
      job.started = true
      active++
      job.run()
    }
  }

  function read<T>(load: (signal: AbortSignal) => Promise<T>, options: ReadOptions = {}): Promise<T> {
    const { key, signal } = options
    if (signal?.aborted) return Promise.reject(signal.reason ?? cancelledRead())
    let job = key === undefined ? undefined : shared.get(key)
    if (!job) {
      if (active >= maxActive && waiting.length >= maxWaiting) {
        return Promise.reject(new CollectionReadError('busy', 'Too many collection reads'))
      }
      const controller = new AbortController()
      let resolve!: (value: T) => void
      let reject!: (reason: unknown) => void
      const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no })
      const created: Job = {
        key, controller, promise, users: 0, started: false, done: false,
        run: () => {
          void Promise.resolve().then(() => {
            controller.signal.throwIfAborted()
            return load(controller.signal)
          }).then(resolve, reject).finally(() => {
            created.done = true
            active--
            unlink(created)
            pump()
          })
        },
        release: reject,
      }
      job = created
      if (key !== undefined) shared.set(key, job)
      waiting.push(job)
    }
    const selected = job
    selected.users++
    const promise = selected.promise as Promise<T>
    const result = signal ? withReadSignal(promise, signal) : promise
    pump()
    return result.finally(() => {
      selected.users--
      if (selected.users || selected.done) return
      unlink(selected)
      selected.controller.abort(cancelledRead())
      if (!selected.started) {
        const index = waiting.indexOf(selected)
        if (index >= 0) waiting.splice(index, 1)
        selected.done = true
        selected.release(cancelledRead())
      }
    })
  }

  return { read, usage: () => ({ active, waiting: waiting.length }) }
}

export const collectionReads = createCollectionReadPool()

const owners = new WeakMap<object, number>()
let sequence = 0

/** Identity keys never share a read between different profile cache owners. */
export function collectionReadKey(owner: object, ...parts: unknown[]) {
  let id = owners.get(owner)
  if (id === undefined) {
    id = ++sequence
    owners.set(owner, id)
  }
  return `${id}:${JSON.stringify(parts)}`
}
