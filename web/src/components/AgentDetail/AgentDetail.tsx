import { useEffect, useRef, useState } from 'react'
import { AgentChat } from '@/components/AgentChat/AgentChat'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Panel } from '@/components/Panel/Panel'
import { PHONE_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import { cn } from '@/lib/utils'
import { SessionFacts } from './SessionFacts'
import {
  agentLabel,
  asksQuestion,
  blockedLabel,
  claudeSummary,
  uiStatus,
  type ActHandler,
  type AgentInfo,
  type ClaudeAgent,
} from '@/lib/agents'

export interface AgentDetailProps {
  agent: AgentInfo
  /** The Claude Code session behind this terminal, when one was found. */
  claude?: ClaudeAgent | null
  /** The action in flight, as `terminal:kind`. */
  busy?: string | null
  /** Sends one action; a returned promise lets a two-step answer keep order. */
  onAct: ActHandler
}

/** One agent: its status, the controls, and the chat surface. */
export function AgentDetail({ agent, claude, busy, onAct }: AgentDetailProps) {
  const [confirmKill, setConfirmKill] = useState(false)
  const [expanded, setExpanded] = useState(false)
  const overlay = useRef<HTMLDivElement>(null)
  const trigger = useRef<HTMLButtonElement>(null)
  const wasExpanded = useRef(false)
  const status = uiStatus(agent)
  const blocked = blockedLabel(agent.agent_state)
  const question = asksQuestion(agent.agent_state)
  const session = claude ? claudeSummary(claude) : null
  const phone = useMediaQuery(PHONE_QUERY)
  const inFlight = (kind: string) => busy === `${agent.id}:${kind}`

  // The expanded view is modal: Escape closes it and focus stays inside it.
  // The trigger lives in the panel header, behind the overlay, and the list of
  // focusable controls has disabled entries a Tab skips; so the key wrap is
  // backed by a focus guard that pulls focus back whenever it lands outside.
  useEffect(() => {
    if (!expanded) return
    const focusableIn = (element: HTMLElement) =>
      element.querySelectorAll<HTMLElement>(
        'button:not([disabled]), [href], input:not([disabled]), textarea:not([disabled]), select:not([disabled]), [tabindex]:not([tabindex="-1"])',
      )
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        setExpanded(false)
        return
      }
      if (event.key !== 'Tab') return
      const element = overlay.current
      if (!element) return
      const focusable = focusableIn(element)
      const first = focusable[0]
      const last = focusable[focusable.length - 1]
      if (!first || !last) return
      const active = document.activeElement
      if (event.shiftKey && active === first) {
        event.preventDefault()
        last.focus()
      } else if (!event.shiftKey && active === last) {
        event.preventDefault()
        first.focus()
      }
    }
    const onFocusIn = (event: FocusEvent) => {
      const element = overlay.current
      if (!element || element.contains(event.target as Node)) return
      const first = focusableIn(element)[0]
      ;(first ?? element).focus()
    }
    window.addEventListener('keydown', onKeyDown)
    document.addEventListener('focusin', onFocusIn)
    return () => {
      window.removeEventListener('keydown', onKeyDown)
      document.removeEventListener('focusin', onFocusIn)
    }
  }, [expanded])

  // The trigger unmounts while the overlay is open, so opening moves focus
  // into the modal and closing puts it back on the trigger.
  useEffect(() => {
    if (expanded) {
      wasExpanded.current = true
      overlay.current?.focus()
      return
    }
    if (!wasExpanded.current) return
    wasExpanded.current = false
    trigger.current?.focus()
  }, [expanded])

  return (
    <Panel
      title={agentLabel(agent)}
      description={`${agent.agent_kind ?? 'agent'} · ${agent.cwd ?? 'unknown directory'}`}
      status={status}
      // The agent is the screen: the panel fills the height between the app bar
      // and the tab bar, and the chat spends whatever its header leaves. A
      // share of the viewport put the composer under the bar, so focusing it
      // scrolled the page; a `dvh` height also changed under the reader every
      // time the browser hid its address bar. A floor keeps the card taller
      // than its rows, so a short viewport scrolls the page instead of drawing
      // the composer outside the border; it is taller from `md` up because the
      // strip's 280 px floor holds there and not on a phone, and because the
      // answer bar's wrapped button row is the tallest thing the card holds.
      // A finger needs a taller target than a mouse pointer.
      className={cn(
        'pointer-coarse:[&_button]:min-h-10',
        !expanded &&
          'flex h-[calc(100svh-var(--app-scroll-offset)-var(--app-tab-bar))] flex-col max-md:min-h-[26rem] md:min-h-[42rem]',
      )}
      actions={
        !expanded && (
          <Button ref={trigger} size="xs" variant="outline" onClick={() => setExpanded(true)}>
            Full screen
          </Button>
        )
      }
    >
      {/* Always mounted: a live region that appears already filled does not
          announce the change from idle to waiting. */}
      <p className="mb-2 min-h-4 text-xs text-status-waiting" aria-live="polite">
        {blocked ? `Waiting: ${blocked}` : '\u00A0'}
      </p>
      {session && !phone && <SessionFacts session={session} className="mb-3" />}
      {/* A phone folds the session facts and the rare, destructive Kill into
          one line, so the chat keeps the height. */}
      {phone && (
        <details className="group mb-2 text-xs">
          <summary className="flex min-h-10 cursor-pointer items-center gap-1.5 text-muted-foreground">
            <span className="transition-transform group-open:rotate-90" aria-hidden>
              ▸
            </span>
            {session ? `${session.model} · ${session.tokens} · ${session.cost}` : 'More'}
          </summary>
          <div className="flex flex-col gap-2 pt-1 pb-2">
            {session && <SessionFacts session={session} />}
            <Button
              size="sm"
              variant="destructive"
              className="self-start"
              disabled={inFlight('kill')}
              onClick={() => setConfirmKill(true)}
            >
              Kill
            </Button>
          </div>
        </details>
      )}
      <div className="mb-3 flex flex-wrap gap-1">
        {/* A phone offers Approve and Deny only while a prompt waits. */}
        {!question && (blocked || !phone) && (
          <>
            <Button
              size="xs"
              variant={blocked ? 'default' : 'outline'}
              disabled={inFlight('approve') || !blocked}
              title={blocked ? undefined : 'no prompt is waiting'}
              onClick={() => onAct({ kind: 'approve' })}
            >
              Approve
            </Button>
            <Button
              size="xs"
              variant={blocked ? 'outline' : 'quiet'}
              disabled={inFlight('deny') || !blocked}
              onClick={() => onAct({ kind: 'deny' })}
            >
              Deny
            </Button>
          </>
        )}
        <Button
          size="xs"
          variant="outline"
          disabled={inFlight('interrupt')}
          onClick={() => onAct({ kind: 'interrupt' })}
        >
          Interrupt
        </Button>
        {!phone && (
          <Button
            size="xs"
            variant="destructive"
            disabled={inFlight('kill')}
            onClick={() => setConfirmKill(true)}
          >
            Kill
          </Button>
        )}
      </div>
      <div
        ref={overlay}
        role={expanded ? 'dialog' : undefined}
        aria-modal={expanded || undefined}
        aria-label={expanded ? 'Expanded agent view' : undefined}
        tabIndex={expanded ? -1 : undefined}
        className={
          expanded
            ? 'fixed inset-2 z-50 flex flex-col gap-2 overscroll-contain rounded-xl border bg-popover p-4 text-popover-foreground shadow-[0_12px_32px_rgb(0_0_0/0.2)] focus:outline-none'
            : 'flex min-h-0 flex-1 flex-col'
        }
      >
        {expanded && (
          <div className="flex flex-wrap items-center justify-between gap-2">
            <p className="min-w-0 truncate text-sm font-semibold">{agentLabel(agent)}</p>
            <Button size="xs" variant="outline" onClick={() => setExpanded(false)}>
              Exit full screen
            </Button>
          </div>
        )}
        <AgentChat
          agent={agent}
          claude={claude}
          busy={busy}
          onAct={onAct}
          className="h-auto min-h-0 flex-1"
        />
      </div>

      <Dialog open={confirmKill} onOpenChange={setConfirmKill}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Kill {agentLabel(agent)}?</DialogTitle>
            <DialogDescription>
              This ends the agent's terminal and the program running in it.
            </DialogDescription>
          </DialogHeader>
          <DialogFooter showCloseButton>
            <Button
              variant="destructive"
              onClick={() => {
                onAct({ kind: 'kill' })
                setConfirmKill(false)
              }}
            >
              Kill
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </Panel>
  )
}
