import { act, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { parseAgentDialog, type AgentDialog } from '@/lib/agent-dialog'
import { screens } from '@/lib/agent-dialog.fixtures'
import type { AgentAction } from '@/lib/agents'
import { DialogCard } from './DialogCard'

function dialogOf(text: string): AgentDialog {
  const dialog = parseAgentDialog(text)
  if (!dialog) throw new Error('fixture did not parse')
  return dialog
}

function setup(text: string) {
  const onAct = vi.fn<(action: AgentAction) => Promise<void>>(async () => undefined)
  const onStep = vi.fn<() => void>()
  const onUseKeys = vi.fn<() => void>()
  render(<DialogCard dialog={dialogOf(text)} onAct={onAct} onStep={onStep} onUseKeys={onUseKeys} />)
  return { onAct, onStep, onUseKeys }
}

afterEach(() => {
  vi.useRealTimers()
})

describe('DialogCard', () => {
  it('picks an option with its number key', async () => {
    const user = userEvent.setup()
    const { onAct, onStep } = setup(screens.single)

    expect(screen.getByText('Pick a fruit')).toBeVisible()
    await user.click(screen.getByRole('button', { name: /Banana/ }))

    expect(onAct).toHaveBeenCalledExactlyOnceWith({ kind: 'keys', keys: ['2'] })
    expect(onStep).toHaveBeenCalledOnce()
  })

  it('selects the free-text option, then types the answer', async () => {
    const user = userEvent.setup()
    const { onAct } = setup(screens.single)

    await user.click(screen.getByRole('button', { name: /Type something else/ }))
    expect(onAct).not.toHaveBeenCalled()
    await user.type(screen.getByLabelText('Your answer'), 'A mango{Enter}')

    expect(onAct.mock.calls).toEqual([
      [{ kind: 'keys', keys: ['4'] }],
      [{ kind: 'answer', text: 'A mango' }],
    ])
  })

  it('waits for the key before it sends the text', async () => {
    const user = userEvent.setup()
    let release: () => void = () => undefined
    const order: string[] = []
    const onAct = vi.fn<(action: AgentAction) => Promise<void>>(async (action) => {
      order.push(action.kind)
      if (action.kind === 'keys') await new Promise<void>((resolve) => (release = resolve))
    })
    render(<DialogCard dialog={dialogOf(screens.single)} onAct={onAct} />)

    await user.click(screen.getByRole('button', { name: /Type something else/ }))
    await user.type(screen.getByLabelText('Your answer'), 'A mango{Enter}')
    expect(order).toEqual(['keys'])
    release()

    await vi.waitFor(() => expect(order).toEqual(['keys', 'answer']))
  })

  it('stops a free-text answer whose first step was refused, and keeps the text', async () => {
    const user = userEvent.setup()
    const onAct = vi.fn<(action: AgentAction) => Promise<boolean>>(async () => false)
    render(<DialogCard dialog={dialogOf(screens.single)} onAct={onAct} />)

    await user.click(screen.getByRole('button', { name: /Type something else/ }))
    await user.type(screen.getByLabelText('Your answer'), 'A mango{Enter}')

    await vi.waitFor(() => expect(onAct).toHaveBeenCalledOnce())
    expect(onAct).toHaveBeenCalledWith({ kind: 'keys', keys: ['4'] })
    expect(screen.getByLabelText('Your answer')).toHaveValue('A mango')
  })

  it('sends nothing when the screen no longer shows the dialog', async () => {
    const user = userEvent.setup()
    const onAct = vi.fn<(action: AgentAction) => Promise<boolean>>(async () => true)
    const confirm = vi.fn<(dialog: AgentDialog) => Promise<boolean>>(async () => false)
    render(<DialogCard dialog={dialogOf(screens.permission)} onAct={onAct} confirm={confirm} />)

    await user.click(screen.getByRole('button', { name: 'Yes' }))

    await vi.waitFor(() => expect(confirm).toHaveBeenCalledOnce())
    expect(confirm.mock.calls[0]?.[0]).toMatchObject({
      kind: 'permission',
      detail: ['touch spike-file.txt'],
    })
    expect(onAct).not.toHaveBeenCalled()
    await vi.waitFor(() =>
      expect(screen.getByRole('status')).toHaveTextContent('The prompt changed'),
    )
  })

  it('lets the changed-prompt notice fade', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true })
    const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime })
    render(
      <DialogCard
        dialog={dialogOf(screens.permission)}
        onAct={async () => true}
        confirm={async () => false}
      />,
    )

    await user.click(screen.getByRole('button', { name: 'Yes' }))
    await vi.waitFor(() =>
      expect(screen.getByRole('status')).toHaveTextContent('The prompt changed'),
    )
    // The card's NOTICE_MS.
    await act(() => vi.advanceTimersByTimeAsync(6000))

    expect(screen.getByRole('status').textContent).toBe('')
  })

  it('types straight into a free-text row that is already open', async () => {
    const user = userEvent.setup()
    const { onAct } = setup(screens.typing)

    await user.type(screen.getByLabelText('Your answer'), 'Medium please{Enter}')

    expect(onAct).toHaveBeenCalledExactlyOnceWith({ kind: 'answer', text: 'Medium please' })
  })

  it('toggles multi-select options and moves to the next question', async () => {
    const user = userEvent.setup()
    const { onAct } = setup(screens.multi)

    expect(screen.getByRole('button', { name: /Red/ })).toHaveAttribute('aria-pressed', 'true')
    expect(screen.getByRole('button', { name: /Green/ })).toHaveAttribute('aria-pressed', 'false')
    await user.click(screen.getByRole('button', { name: /Green/ }))
    await user.click(screen.getByRole('button', { name: 'Next' }))

    expect(onAct.mock.calls).toEqual([
      [{ kind: 'keys', keys: ['2'] }],
      [{ kind: 'keys', keys: ['right'] }],
    ])
  })

  it('shows the answers before they are sent', async () => {
    const user = userEvent.setup()
    const { onAct } = setup(screens.submit)

    expect(screen.getByText('Size: Medium please')).toBeVisible()
    await user.click(screen.getByRole('button', { name: 'Submit answers' }))

    expect(onAct).toHaveBeenCalledExactlyOnceWith({ kind: 'keys', keys: ['1'] })
  })

  it('shows what a permission prompt would run and answers it', async () => {
    const user = userEvent.setup()
    const { onAct } = setup(screens.permission)

    expect(screen.getByText('touch spike-file.txt')).toBeVisible()
    await user.click(screen.getByRole('button', { name: 'No' }))

    expect(onAct).toHaveBeenCalledExactlyOnceWith({ kind: 'keys', keys: ['4'] })
  })

  it('hands over to the plain key controls on request', async () => {
    const user = userEvent.setup()
    const { onUseKeys } = setup(screens.permission)

    await user.click(screen.getByRole('button', { name: 'Answer with keys instead' }))

    expect(onUseKeys).toHaveBeenCalledOnce()
  })
})
