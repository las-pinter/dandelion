import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { screens } from '@/lib/agent-dialog.fixtures'
import type { AgentAction, AgentInfo, ClaudeAgent } from '@/lib/agents'
import { AgentChat } from './AgentChat'

vi.mock('@/hooks/use-transcript', () => ({
  useTranscript: () => ({
    records: [],
    subagents: [],
    hasEarlier: false,
    loading: false,
    error: null,
    loadEarlier: () => undefined,
  }),
}))

const dialogs = vi.hoisted(() => ({ screen: null as string | null, loaded: true }))

vi.mock('@/hooks/use-agent-dialog', async () => {
  const { parseAgentDialog } = await import('@/lib/agent-dialog')
  return {
    useAgentDialog: (_terminal: string, watching: boolean) => ({
      dialog:
        watching && dialogs.loaded && dialogs.screen ? parseAgentDialog(dialogs.screen) : null,
      loaded: watching && dialogs.loaded,
      refresh: () => undefined,
      confirm: async () => true,
    }),
  }
})

vi.mock('@/components/XtermPane/XtermPane', () => ({
  XtermPane: ({ minFontSize }: { minFontSize?: number }) => (
    <div data-testid="xterm-pane" data-min-font={minFontSize ?? 'default'} />
  ),
}))

/** A phone-width viewport: every media query of the phone layout matches. */
beforeEach(() => {
  dialogs.screen = null
  dialogs.loaded = true
  vi.stubGlobal(
    'matchMedia',
    vi.fn((query: string) => ({
      media: query,
      matches: true,
      addEventListener: () => undefined,
      removeEventListener: () => undefined,
    })),
  )
})

afterEach(() => {
  vi.unstubAllGlobals()
})

const agent: AgentInfo = {
  id: 't7',
  title: 'claude in dandelion',
  cwd: '/home/dev/dandelion',
  labels: {},
  agent_kind: 'claude-code',
  agent_state: { state: 'working', blocked_reason: null, progress: null },
  lifecycle: 'live',
  created_ms: 1_700_000_000_000,
  exit_code: null,
  finished_reason: null,
}

const claude = {
  terminal: 't7',
  sessionId: '0f3c2b1a-aaaa-bbbb-cccc-0123456789ab',
  cwd: '/home/dev/dandelion',
  name: 'dandelion-a6',
  agent: null,
  version: '2.1.330',
  status: 'busy',
  waitingFor: null,
  updatedAt: 1795372085544,
  usage: {
    sessionId: '0f3c2b1a-aaaa-bbbb-cccc-0123456789ab',
    models: [],
    tokens: {
      inputTokens: 0,
      outputTokens: 0,
      cacheReadInputTokens: 0,
      cacheCreationInputTokens: 0,
    },
    costUsd: 0,
    unpricedModels: [],
    messages: 0,
  },
} satisfies ClaudeAgent

function withState(state: AgentInfo['agent_state']): AgentInfo {
  return { ...agent, agent_state: state }
}

const pane = (name: 'Chat' | 'Terminal') => screen.getByRole('button', { name })
const onAct = () => vi.fn<(action: AgentAction) => void>()

describe('AgentChat on a phone', () => {
  it('shows the chat alone, and the terminal alone on request', async () => {
    const user = userEvent.setup()
    render(<AgentChat agent={agent} claude={claude} onAct={onAct()} />)

    expect(pane('Chat')).toHaveAttribute('aria-pressed', 'true')
    expect(screen.queryByTestId('xterm-pane')).toBeNull()
    expect(screen.queryByRole('button', { name: 'Hide terminal' })).toBeNull()

    await user.click(pane('Terminal'))

    expect(pane('Terminal')).toHaveAttribute('aria-pressed', 'true')
    expect(screen.getByTestId('xterm-pane')).toBeInTheDocument()
    expect(screen.getByText('No messages yet.').closest('.hidden')).not.toBeNull()
    // The composer stays, so a prompt can go out from either pane.
    expect(screen.getByLabelText('Prompt')).toBeInTheDocument()
  })

  it('keeps the terminal text readable until the owner asks to fit the width', async () => {
    const user = userEvent.setup()
    render(<AgentChat agent={agent} claude={claude} onAct={onAct()} />)
    await user.click(pane('Terminal'))

    const fit = screen.getByRole('button', { name: 'Fit width' })
    expect(fit).toHaveAttribute('aria-pressed', 'false')
    expect(screen.getByTestId('xterm-pane')).toHaveAttribute('data-min-font', '11')

    await user.click(fit)

    expect(fit).toHaveAttribute('aria-pressed', 'true')
    expect(screen.getByTestId('xterm-pane')).toHaveAttribute('data-min-font', 'default')
  })

  it('brings the terminal forward for a wait the cards cannot show', () => {
    const other = withState({ state: 'blocked', blocked_reason: 'other', progress: null })
    render(<AgentChat agent={other} claude={claude} onAct={onAct()} />)

    expect(pane('Terminal')).toHaveAttribute('aria-pressed', 'true')
  })

  it('keeps the chat for a question the card can answer', () => {
    dialogs.screen = screens.single
    const question = withState({ state: 'blocked', blocked_reason: 'question', progress: null })
    render(<AgentChat agent={question} claude={claude} onAct={onAct()} />)

    expect(pane('Chat')).toHaveAttribute('aria-pressed', 'true')
    expect(screen.getByRole('region', { name: 'Question' })).toBeInTheDocument()
  })

  it('keeps the chat while the first screen read is still out', () => {
    dialogs.loaded = false
    const question = withState({ state: 'blocked', blocked_reason: 'question', progress: null })
    render(<AgentChat agent={question} claude={claude} onAct={onAct()} />)

    expect(pane('Chat')).toHaveAttribute('aria-pressed', 'true')
  })

  it('brings the terminal forward when the screen shows no dialog it knows', () => {
    const question = withState({ state: 'blocked', blocked_reason: 'question', progress: null })
    render(<AgentChat agent={question} claude={claude} onAct={onAct()} />)

    expect(pane('Terminal')).toHaveAttribute('aria-pressed', 'true')
  })

  it('brings the terminal forward when the owner answers with keys', async () => {
    const user = userEvent.setup()
    dialogs.screen = screens.single
    const question = withState({ state: 'blocked', blocked_reason: 'question', progress: null })
    render(<AgentChat agent={question} claude={claude} onAct={onAct()} />)

    await user.click(screen.getByRole('button', { name: 'Answer with keys instead' }))

    expect(pane('Terminal')).toHaveAttribute('aria-pressed', 'true')
    expect(screen.getByRole('form', { name: 'Answer the question' })).toBeInTheDocument()
  })

  it('holds a chosen pane until the agent changes state', async () => {
    const user = userEvent.setup()
    const { rerender } = render(<AgentChat agent={agent} claude={claude} onAct={onAct()} />)
    await user.click(pane('Terminal'))

    rerender(
      <AgentChat
        agent={withState({ state: 'idle', blocked_reason: null, progress: null })}
        claude={claude}
        onAct={onAct()}
      />,
    )

    expect(pane('Chat')).toHaveAttribute('aria-pressed', 'true')
  })
})
