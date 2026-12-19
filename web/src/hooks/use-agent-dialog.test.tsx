import { act, renderHook, waitFor } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { screens } from '@/lib/agent-dialog.fixtures'
import { useAgentDialog } from './use-agent-dialog'

const { get } = vi.hoisted(() => ({
  get: vi.fn<(path: string, options?: unknown) => Promise<{ data?: unknown; error?: unknown }>>(),
}))

vi.mock('@/api/client', () => ({ api: { GET: get } }))

const screenOf = (text: string) => ({
  data: { text, complete: true, truncated: false, origin: 'screen' },
})

beforeEach(() => {
  get.mockReset()
})

afterEach(() => {
  vi.useRealTimers()
})

describe('useAgentDialog', () => {
  it('reads the screen of a watched agent and parses its dialog', async () => {
    get.mockResolvedValue(screenOf(screens.single))
    const { result } = renderHook(() => useAgentDialog('t7', true))

    await waitFor(() => expect(result.current.dialog?.kind).toBe('question'))
    expect(get).toHaveBeenCalledWith('/api/agents/{terminal}/screen', {
      params: { path: { terminal: 't7' } },
    })
  })

  it('says when the first read is back, and keeps the dialog through a failed read', async () => {
    vi.useFakeTimers()
    get.mockResolvedValue(screenOf(screens.single))
    const { result } = renderHook(() => useAgentDialog('t7', true))
    expect(result.current.loaded).toBe(false)

    await act(() => vi.advanceTimersByTimeAsync(0))
    expect(result.current.loaded).toBe(true)
    expect(result.current.dialog?.kind).toBe('question')

    get.mockRejectedValue(new Error('the backend failed'))
    await act(() => vi.advanceTimersByTimeAsync(2000))
    expect(get).toHaveBeenCalledTimes(2)
    expect(result.current.dialog?.kind).toBe('question')
  })

  it('counts a failed first read as no dialog', async () => {
    get.mockResolvedValue({ error: { error: 'backend', message: 'the backend failed' } })
    const { result } = renderHook(() => useAgentDialog('t7', true))

    await waitFor(() => expect(result.current.loaded).toBe(true))
    expect(result.current.dialog).toBeNull()
  })

  it('reads nothing while the agent is not watched', async () => {
    get.mockResolvedValue(screenOf(screens.single))
    const { result } = renderHook(() => useAgentDialog('t7', false))

    await new Promise((resolve) => setTimeout(resolve, 20))
    expect(get).not.toHaveBeenCalled()
    expect(result.current.dialog).toBeNull()
  })

  it('drops the old dialog when the watch ends and starts again', async () => {
    get.mockResolvedValue(screenOf(screens.single))
    const { result, rerender } = renderHook(({ on }) => useAgentDialog('t7', on), {
      initialProps: { on: true },
    })
    await waitFor(() => expect(result.current.dialog).not.toBeNull())

    get.mockReturnValue(new Promise(() => undefined))
    rerender({ on: false })
    rerender({ on: true })

    expect(result.current.dialog).toBeNull()
  })

  it('confirms a dialog only while the screen still shows it', async () => {
    get.mockResolvedValue(screenOf(screens.permission))
    const { result } = renderHook(() => useAgentDialog('t7', true))
    await waitFor(() => expect(result.current.dialog?.kind).toBe('permission'))
    const shown = result.current.dialog
    if (!shown) throw new Error('no dialog')

    await expect(result.current.confirm(shown)).resolves.toBe(true)

    // Someone answered at the machine and a new prompt took its place.
    get.mockResolvedValue(screenOf(screens.single))
    let same = true
    await act(async () => {
      same = await result.current.confirm(shown)
    })
    expect(same).toBe(false)
    expect(result.current.dialog?.kind).toBe('question')
  })

  it('reads again after a step, and keeps polling while it waits', async () => {
    vi.useFakeTimers()
    get.mockResolvedValue(screenOf(screens.single))
    const { result } = renderHook(() => useAgentDialog('t7', true))
    await act(() => vi.advanceTimersByTimeAsync(0))
    expect(get).toHaveBeenCalledTimes(1)

    get.mockResolvedValue(screenOf(screens.submit))
    act(() => result.current.refresh())
    await act(() => vi.advanceTimersByTimeAsync(350))
    expect(get).toHaveBeenCalledTimes(2)
    expect(result.current.dialog?.kind).toBe('submit')

    await act(() => vi.advanceTimersByTimeAsync(2000))
    expect(get).toHaveBeenCalledTimes(3)
  })
})
