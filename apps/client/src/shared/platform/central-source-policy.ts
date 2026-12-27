import type { components } from '@meowwave/api-client'
import { invoke } from './invoke'

export type CentralSourcePolicy = components['schemas']['CentralSourcePolicy']
export type CentralSourceSnapshot = components['schemas']['CentralSourceSnapshot']
export type CentralSourceRule = components['schemas']['CentralSourceRule']
export type CentralSourceOperation = components['schemas']['CentralSourceOperation']
export type CentralSourceId = components['schemas']['CentralSourceId']
export type CentralSourceDefinition = components['schemas']['CentralSourceDefinition']

export function readCentralSourcePolicy(): Promise<CentralSourcePolicy> {
  return invoke('source_policy_admin_read')
}

export function writeCentralSourcePolicy(change: CentralSourceSnapshot, requestId: string): Promise<{ version: number }> {
  return invoke('source_policy_admin_write', { change, requestId })
}

export function checkHitmosMirror(host: string): Promise<number | null> {
  return invoke('source_policy_admin_check_mirror', { host })
}
