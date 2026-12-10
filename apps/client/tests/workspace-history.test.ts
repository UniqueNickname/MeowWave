import { describe, expect, it } from 'vitest'
import { useWorkspaceHistory } from '../src/pages/workspace/model/useWorkspaceHistory'

describe('workspace navigation history', () => {
  it('navigates between sections and catalog views and truncates forward history', () => {
    const history = useWorkspaceHistory()
    history.record({ section: 'catalog', view: { kind: 'recent' } })
    history.record({ section: 'catalog', view: { kind: 'search', query: 'music' } })
    history.record({ section: 'settings', view: { kind: 'search', query: 'music' } })
    expect(history.canBack.value).toBe(true)
    expect(history.go(-1)).toEqual({ section: 'catalog', view: { kind: 'search', query: 'music' } })
    expect(history.canForward.value).toBe(true)
    expect(history.go(-1)?.view.kind).toBe('recent')
    expect(history.canBack.value).toBe(false)
    history.record({ section: 'catalog', view: { kind: 'liked' } })
    expect(history.canForward.value).toBe(false)
    expect(history.go(-1)?.view.kind).toBe('recent')
    history.reset()
    expect(history.canBack.value).toBe(false)
  })
})
