import { render, waitFor } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { XtermPane } from './XtermPane'

const mocks = vi.hoisted(() => ({
  disposed: 0,
  resets: 0,
  resized: [] as number[][],
  written: [] as string[],
  fontSize: 0,
}))

vi.mock('@xterm/xterm', () => ({
  Terminal: class {
    cols = 80
    rows = 24
    // The last font the pane set, readable by the tests.
    options = {
      get fontSize() {
        return mocks.fontSize
      },
      set fontSize(size: number) {
        mocks.fontSize = size
      },
    }
    open() {}
    loadAddon() {}
    onData() {
      return { dispose: () => undefined }
    }
    write(data: Uint8Array | string, done?: () => void) {
      if (typeof data === 'string') mocks.written.push(data)
      done?.()
    }
    reset() {
      mocks.resets += 1
    }
    resize(cols: number, rows: number) {
      this.cols = cols
      this.rows = rows
      mocks.resized.push([cols, rows])
    }
    dispose() {
      mocks.disposed += 1
    }
  },
}))

vi.mock('@xterm/addon-fit', () => ({
  FitAddon: class {
    fit() {}
    // A pane 1040 px of glyphs wide: 80 columns at 13 px, more as the font
    // shrinks.
    proposeDimensions() {
      return { cols: Math.floor(1040 / (mocks.fontSize || 13)), rows: 24 }
    }
  },
}))

class FakeSocket {
  static OPEN = 1
  static instances: FakeSocket[] = []
  readonly url: string
  readyState = 0
  sent: unknown[] = []
  private listeners = new Map<string, Set<(event: unknown) => void>>()

  constructor(url: string) {
    this.url = url
    FakeSocket.instances.push(this)
  }

  addEventListener(type: string, listener: (event: unknown) => void) {
    const set = this.listeners.get(type) ?? new Set()
    set.add(listener)
    this.listeners.set(type, set)
  }

  removeEventListener(type: string, listener: (event: unknown) => void) {
    this.listeners.get(type)?.delete(listener)
  }

  send(data: unknown) {
    this.sent.push(data)
  }

  close() {
    this.readyState = 3
  }

  emit(type: string, event: unknown) {
    for (const listener of this.listeners.get(type) ?? []) listener(event)
  }
}

afterEach(() => {
  vi.useRealTimers()
})

beforeEach(() => {
  mocks.disposed = 0
  mocks.resets = 0
  mocks.resized = []
  mocks.written = []
  mocks.fontSize = 0
  FakeSocket.instances = []
  vi.stubGlobal('WebSocket', FakeSocket)
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  )
})

/** The pane defers its socket by one tick; wait for it to exist. */
async function socketCount(expected: number): Promise<void> {
  await waitFor(() => expect(FakeSocket.instances).toHaveLength(expected))
}

describe('XtermPane', () => {
  it('keeps its socket when the parent passes a new callback', async () => {
    const { rerender } = render(
      <XtermPane url="ws://example.test/agents/t1/ws" onClosedWithoutOpen={() => undefined} />,
    )
    await socketCount(1)

    // A parent that re-renders (typing in its prompt box does this) must not
    // tear the terminal down; a reconnect is a visible full repaint.
    rerender(
      <XtermPane url="ws://example.test/agents/t1/ws" onClosedWithoutOpen={() => undefined} />,
    )
    await new Promise((resolve) => setTimeout(resolve, 10))

    expect(FakeSocket.instances).toHaveLength(1)
    expect(mocks.disposed).toBe(0)
  })

  it('renders a read-only pane at the stream terminal size', async () => {
    render(<XtermPane url="ws://example.test/agents/t1/ws" readOnly />)
    await socketCount(1)

    FakeSocket.instances[0]?.emit('message', {
      data: JSON.stringify({ type: 'resized', cols: 158, rows: 73 }),
    })

    await waitFor(() => expect(mocks.resized).toEqual([[158, 73]]))
  })

  it('shrinks the font until the stream width fits, but not below the floor', async () => {
    render(<XtermPane url="ws://example.test/agents/t1/ws" readOnly />)
    await socketCount(1)

    // 100 columns fit at 10.4 px: 1040 px / 100.
    FakeSocket.instances[0]?.emit('message', {
      data: JSON.stringify({ type: 'resized', cols: 100, rows: 30 }),
    })
    await waitFor(() => expect(mocks.fontSize).toBeCloseTo(10.4))

    // 200 columns would need 5.2 px; the default floor holds at 8.
    FakeSocket.instances[0]?.emit('message', {
      data: JSON.stringify({ type: 'resized', cols: 200, rows: 30 }),
    })
    await waitFor(() => expect(mocks.fontSize).toBe(8))
  })

  it('applies a new floor to the stream it shows without a new socket', async () => {
    const url = 'ws://example.test/agents/t1/ws'
    const { rerender } = render(<XtermPane url={url} readOnly minFontSize={11} />)
    await socketCount(1)
    FakeSocket.instances[0]?.emit('message', {
      data: JSON.stringify({ type: 'resized', cols: 200, rows: 30 }),
    })
    await waitFor(() => expect(mocks.fontSize).toBe(11))

    rerender(<XtermPane url={url} readOnly />)
    await waitFor(() => expect(mocks.fontSize).toBe(8))
    rerender(<XtermPane url={url} readOnly minFontSize={11} />)
    await waitFor(() => expect(mocks.fontSize).toBe(11))

    expect(FakeSocket.instances).toHaveLength(1)
    expect(mocks.resized).toEqual([[200, 30]])
  })

  it('keeps its own size when it controls the terminal', async () => {
    render(<XtermPane url="ws://example.test/agents/t1/ws" />)
    await socketCount(1)

    FakeSocket.instances[0]?.emit('message', {
      data: JSON.stringify({ type: 'resized', cols: 158, rows: 73 }),
    })
    await new Promise((resolve) => setTimeout(resolve, 10))

    expect(mocks.resized).toEqual([])
  })

  it('reconnects when the socket url changes', async () => {
    const { rerender } = render(<XtermPane url="ws://example.test/agents/t1/ws" />)
    await socketCount(1)
    const first = FakeSocket.instances[0]
    expect(first).toBeDefined()

    rerender(<XtermPane url="ws://example.test/agents/t2/ws" />)
    await waitFor(() => expect(FakeSocket.instances).toHaveLength(2))

    expect(first?.readyState).toBe(3)
  })

  it('writes the server reason when an opened socket closes', async () => {
    render(<XtermPane url="ws://example.test/terminals/t1/ws" />)
    await socketCount(1)
    vi.useFakeTimers()
    const socket = FakeSocket.instances[0]

    socket?.emit('open', {})
    socket?.emit('message', { data: JSON.stringify({ type: 'closed', reason: 'shell exited' }) })
    socket?.emit('close', {})
    vi.advanceTimersByTime(60_000)

    expect(mocks.written.join('')).toContain('[connection closed: shell exited]')
    // A local shell ends with its socket: nothing to reconnect to.
    expect(FakeSocket.instances).toHaveLength(1)
  })

  it('reconnects a dropped stream after a pause and clears the old screen', async () => {
    render(<XtermPane url="ws://example.test/agents/t1/ws" readOnly reconnect />)
    await socketCount(1)
    vi.useFakeTimers()
    const first = FakeSocket.instances[0]

    first?.emit('open', {})
    first?.emit('message', {
      data: JSON.stringify({ type: 'closed', reason: 'the agent stream failed' }),
    })
    first?.emit('close', {})
    expect(mocks.written.join('')).toContain('[connection closed: the agent stream failed]')
    vi.advanceTimersByTime(999)
    expect(FakeSocket.instances).toHaveLength(1)
    vi.advanceTimersByTime(1)
    expect(FakeSocket.instances).toHaveLength(2)

    FakeSocket.instances[1]?.emit('open', {})
    expect(mocks.resets).toBe(1)
  })

  it('keeps retrying while the server cannot be reached', async () => {
    render(<XtermPane url="ws://example.test/agents/t1/ws" readOnly reconnect />)
    await socketCount(1)
    vi.useFakeTimers()

    FakeSocket.instances[0]?.emit('open', {})
    FakeSocket.instances[0]?.emit('close', {})
    vi.advanceTimersByTime(1000)
    FakeSocket.instances[1]?.emit('close', {})
    vi.advanceTimersByTime(1999)
    expect(FakeSocket.instances).toHaveLength(2)
    vi.advanceTimersByTime(1)

    expect(FakeSocket.instances).toHaveLength(3)
  })

  it('keeps the pause growing for a stream that opens and dies at once', async () => {
    render(<XtermPane url="ws://example.test/agents/t1/ws" readOnly reconnect />)
    await socketCount(1)
    vi.useFakeTimers()

    FakeSocket.instances[0]?.emit('open', {})
    FakeSocket.instances[0]?.emit('close', {})
    vi.advanceTimersByTime(1000)
    FakeSocket.instances[1]?.emit('open', {})
    FakeSocket.instances[1]?.emit('close', {})
    vi.advanceTimersByTime(1999)
    expect(FakeSocket.instances).toHaveLength(2)
    vi.advanceTimersByTime(1)
    expect(FakeSocket.instances).toHaveLength(3)

    // A socket that stays up starts the pause over.
    FakeSocket.instances[2]?.emit('open', {})
    vi.advanceTimersByTime(10_000)
    FakeSocket.instances[2]?.emit('close', {})
    vi.advanceTimersByTime(1000)
    expect(FakeSocket.instances).toHaveLength(4)
  })

  it('stops retrying once the server refuses the stream', async () => {
    render(<XtermPane url="ws://example.test/agents/t1/ws" readOnly reconnect />)
    await socketCount(1)
    vi.useFakeTimers()

    FakeSocket.instances[0]?.emit('open', {})
    FakeSocket.instances[0]?.emit('close', {})
    vi.advanceTimersByTime(1000)
    const retry = FakeSocket.instances[1]
    retry?.emit('message', {
      data: JSON.stringify({ type: 'error', message: 'cannot attach to this agent' }),
    })
    retry?.emit('close', {})
    vi.advanceTimersByTime(60_000)

    expect(FakeSocket.instances).toHaveLength(2)
    expect(mocks.written.join('')).toContain('[reconnect failed: cannot attach to this agent]')
  })

  it('does not reconnect after it unmounts', async () => {
    const { unmount } = render(
      <XtermPane url="ws://example.test/agents/t1/ws" readOnly reconnect />,
    )
    await socketCount(1)
    vi.useFakeTimers()

    FakeSocket.instances[0]?.emit('open', {})
    FakeSocket.instances[0]?.emit('close', {})
    unmount()
    vi.advanceTimersByTime(60_000)

    expect(FakeSocket.instances).toHaveLength(1)
  })
})
