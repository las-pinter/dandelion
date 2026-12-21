import { useEffect, useId, useState } from 'react'
import { Check } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Textarea } from '@/components/ui/textarea'
import type { AgentDialog, DialogOption } from '@/lib/agent-dialog'
import type { ActHandler, AgentAction } from '@/lib/agents'
import { cn } from '@/lib/utils'

export interface DialogCardProps {
  /** The dialog read off the agent's screen. */
  dialog: AgentDialog
  /** An action is in flight; the choices stay visible but disabled. */
  busy?: boolean
  /**
   * Sends one action; awaited so a two-step answer keeps its order, and a
   * `false` result stops the steps after it.
   */
  onAct: ActHandler
  /**
   * Resolves to whether the screen still shows `dialog`; a choice is sent
   * only then, so a tap never answers a prompt that replaced this one.
   */
  confirm?: (dialog: AgentDialog) => Promise<boolean>
  /** Called after each step, so the caller reads the changed screen. */
  onStep?: () => void
  /** Switches to the plain key controls. */
  onUseKeys?: () => void
}

/** How long the "prompt changed" notice stays. */
const NOTICE_MS = 6000

const keysFor = (option: DialogOption): AgentAction => ({
  kind: 'keys',
  keys: [String(option.number)],
})

/** One tappable option: a label, and its description underneath. */
function Choice({
  option,
  busy,
  primary,
  onPick,
}: {
  option: DialogOption
  busy?: boolean
  primary?: boolean
  onPick: () => void
}) {
  const box = option.checked
  return (
    <button
      type="button"
      disabled={busy}
      aria-pressed={box}
      onClick={onPick}
      className={cn(
        'flex min-h-11 w-full items-start gap-2 rounded-lg border px-3 py-2 text-left text-sm transition-colors duration-[120ms] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring disabled:opacity-45',
        primary ? 'border-primary bg-primary text-primary-foreground' : 'bg-card hover:bg-muted',
      )}
    >
      {box !== undefined && (
        <span
          aria-hidden
          className={cn(
            'mt-0.5 flex size-4 shrink-0 items-center justify-center rounded border',
            box && 'border-primary bg-primary text-primary-foreground',
          )}
        >
          {box && <Check className="size-3" />}
        </span>
      )}
      <span className="flex min-w-0 flex-col">
        <span className="font-medium break-words">{option.label}</span>
        {option.description && (
          <span
            className={cn(
              'text-xs break-words',
              primary ? 'text-primary-foreground/80' : 'text-muted-foreground',
            )}
          >
            {option.description}
          </span>
        )}
      </span>
    </button>
  )
}

/**
 * A Claude Code dialog as tappable choices: a question (single or
 * multi-select, several questions, a free-text answer), the submit step, or a
 * permission prompt. Each choice presses the number key the dialog itself
 * offers (docs/tech/claude-question-dialog.md).
 */
export function DialogCard({ dialog, busy, onAct, confirm, onStep, onUseKeys }: DialogCardProps) {
  // The free-text field: opened from the "Type something else" option, or
  // already open when the dialog shows the row in typing mode.
  const [writing, setWriting] = useState<DialogOption | null>(null)
  const [text, setText] = useState('')
  // A tap in flight (the screen check and the keys): the choices wait for it.
  const [pending, setPending] = useState(false)
  // The last tap found a different prompt on the screen and sent nothing.
  const [changed, setChanged] = useState(false)
  const locked = busy || pending

  // The notice is about the tap just made; it fades once the new prompt has
  // had time to be read.
  useEffect(() => {
    if (!changed) return
    const timer = window.setTimeout(() => setChanged(false), NOTICE_MS)
    return () => window.clearTimeout(timer)
  }, [changed])
  const fieldId = useId()

  // Resolves to whether every step was sent. Nothing is sent when the screen
  // no longer shows this dialog, and a refused step stops the rest: the text
  // of a free-text answer must not land in whatever row is selected.
  const run = async (...actions: AgentAction[]): Promise<boolean> => {
    setPending(true)
    setChanged(false)
    try {
      if (confirm && !(await confirm(dialog))) {
        setChanged(true)
        return false
      }
      let sent = true
      for (const action of actions) {
        if ((await onAct(action)) === false) {
          sent = false
          break
        }
      }
      onStep?.()
      return sent
    } finally {
      setPending(false)
    }
  }

  const typing = dialog.kind === 'question' && dialog.typing
  const other = dialog.kind === 'question' ? dialog.options.find((option) => option.other) : null
  const fieldOpen = writing !== null || typing

  const sendText = async () => {
    if (text.trim() === '') return
    // The row only takes text once it is selected; an open row already is.
    const answer: AgentAction = { kind: 'answer', text }
    const sent = await (typing || !writing ? run(answer) : run(keysFor(writing), answer))
    // A failed send keeps the text, so it can be sent again.
    if (!sent) return
    setText('')
    setWriting(null)
  }

  return (
    <section
      aria-label={dialog.kind === 'permission' ? 'Permission prompt' : 'Question'}
      className="flex max-h-[60svh] shrink-0 flex-col gap-2 overflow-y-auto rounded-xl border border-status-waiting/40 bg-status-waiting/5 p-2.5"
    >
      {dialog.kind === 'question' && (
        <>
          <div className="flex flex-wrap items-center gap-1.5 text-xs text-status-waiting">
            {dialog.tabs.length > 0
              ? dialog.tabs.map((tab) => (
                  <span key={tab.header} className="rounded-md border px-1.5 py-0.5">
                    {tab.header}
                    {tab.done && ' ✓'}
                  </span>
                ))
              : dialog.header && <span>{dialog.header}</span>}
          </div>
          <p className="text-sm font-semibold">{dialog.question}</p>
          <div className="flex flex-col gap-1.5">
            {dialog.options
              .filter((option) => !option.other)
              .map((option) => (
                <Choice
                  key={option.number}
                  option={option}
                  busy={locked}
                  onPick={() => void run(keysFor(option))}
                />
              ))}
            {other && !fieldOpen && (
              <Choice
                option={{ ...other, label: 'Type something else…' }}
                busy={locked}
                onPick={() => setWriting(other)}
              />
            )}
          </div>
          {dialog.multiSelect && (
            <Button
              size="lg"
              variant="outline"
              disabled={locked}
              onClick={() => void run({ kind: 'keys', keys: ['right'] })}
            >
              Next
            </Button>
          )}
        </>
      )}

      {dialog.kind === 'submit' && (
        <>
          <p className="text-sm font-semibold">Send these answers?</p>
          <ul className="flex flex-col gap-0.5 text-sm">
            {dialog.summary.map((line) => (
              <li key={line} className="break-words">
                {line}
              </li>
            ))}
          </ul>
          <div className="flex flex-col gap-1.5">
            {dialog.options.map((option, index) => (
              <Choice
                key={option.number}
                option={option}
                busy={locked}
                primary={index === 0}
                onPick={() => void run(keysFor(option))}
              />
            ))}
          </div>
        </>
      )}

      {dialog.kind === 'permission' && (
        <>
          <p className="text-sm font-semibold">{dialog.tool}</p>
          {dialog.description && (
            <p className="text-xs text-muted-foreground">{dialog.description}</p>
          )}
          {dialog.detail.length > 0 && (
            <pre className="max-h-40 overflow-auto rounded-md border bg-card p-2 font-mono text-xs whitespace-pre-wrap break-all">
              {dialog.detail.join('\n')}
            </pre>
          )}
          <div className="flex flex-col gap-1.5">
            {dialog.options.map((option, index) => (
              <Choice
                key={option.number}
                option={option}
                busy={locked}
                primary={index === 0}
                onPick={() => void run(keysFor(option))}
              />
            ))}
          </div>
        </>
      )}

      {fieldOpen && (
        <form
          className="flex items-end gap-2 rounded-lg border bg-card p-1.5"
          onSubmit={(event) => {
            event.preventDefault()
            void sendText()
          }}
        >
          <label htmlFor={fieldId} className="sr-only">
            Your answer
          </label>
          <Textarea
            id={fieldId}
            rows={1}
            autoFocus
            value={text}
            onChange={(event) => setText(event.target.value)}
            onKeyDown={(event) => {
              if (event.key !== 'Enter' || event.shiftKey || event.nativeEvent.isComposing) return
              event.preventDefault()
              void sendText()
            }}
            placeholder="Type your answer"
            className="max-h-40 min-h-11 flex-1 resize-none border-0 bg-transparent py-2 shadow-none focus-visible:outline-0"
          />
          <Button type="submit" size="lg" disabled={locked || text.trim() === ''}>
            Send
          </Button>
        </form>
      )}

      {/* Always mounted, so the notice is announced when its text appears. */}
      <p role="status" className={cn('text-xs text-status-waiting', !changed && 'sr-only')}>
        {changed ? 'The prompt changed before the tap was sent. Check it and tap again.' : ''}
      </p>

      {onUseKeys && (
        <Button size="sm" variant="quiet" className="self-start" onClick={onUseKeys}>
          Answer with keys instead
        </Button>
      )}
    </section>
  )
}
