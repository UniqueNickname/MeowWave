import type { PlatformCapabilities, RuntimeInfo } from '../../src/shared/platform'
import type runtimeFixture from './native-runtime.json'
import { invoke } from '../../src/shared/platform'

export function compileIpcContractFixture() {
  void invoke('auth_profile')
  // @ts-expect-error misspelled and unregistered commands must fail vue-tsc.
  void invoke('auth_proflie')
}

type BridgeRuntime = Omit<RuntimeInfo, 'capabilities'> & { capabilities: PlatformCapabilities }
type Extends<A, B> = [A] extends [B] ? true : false
export const nativeRuntimeFixtureIsComplete: Extends<typeof runtimeFixture, BridgeRuntime> = true
export const nativeRuntimeFixtureHasNoExtras: Extends<BridgeRuntime, typeof runtimeFixture> = true
