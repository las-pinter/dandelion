import { useCallback, useEffect, useState } from 'react'
import { api } from '@/api/client'
import { parseAgentDialog, type AgentDialog } from '@/lib/agent-dialog'

/** How often the screen is read again while the agent waits. */
const POLL_MS = 2000
/** The pause after a key before the screen shows its effect. */
const SETTLE_MS = 350

export interface AgentDialogState {
  /** The recognised dialog, or null when there is none or it is not watched. */
  dialog: AgentDialog | null
  /** Reads the screen again shortly, after a key changed the dialog. */
  refresh: () => void
}

/**
 * The dialog on one agent's screen while `watching` is true.
 *
 * Reads only the visible screen, which sends nothing to the program. The
 * screen is read again every two seconds (someone at the machine may answer
 * first) and shortly after `refresh`.
 */
export function useAgentDialog(terminal: string, watching: boolean): AgentDialogState {
  // Each read is tagged with the watch it belongs to. A dialog read for an
  // earlier watch must never be shown (and tapped) for the next one.
  const [read, setRead] = useState<{ watch: number; dialog: AgentDialog | null }>({
    watch: -1,
    dialog: null,
  })
  const [nudge, setNudge] = useState(0)
  const [watch, setWatch] = useState({ terminal, watching, count: 0 })
  if (watch.terminal !== terminal || watch.watching !== watching) {
    setWatch({ terminal, watching, count: watch.count + 1 })
  }
  const current = watch.count

  useEffect(() => {
    if (!watching) return
    let cancelled = false
    let timer: number | undefined
    const load = async () => {
      try {
        const { data } = await api.GET('/api/agents/{terminal}/screen', {
          params: { path: { terminal } },
        })
        if (!cancelled)
          setRead({ watch: current, dialog: data ? parseAgentDialog(data.text) : null })
      } catch {
        if (!cancelled) setRead({ watch: current, dialog: null })
      }
      if (!cancelled) timer = window.setTimeout(() => void load(), POLL_MS)
    }
    // A nudge waits for the key to land; the first read goes at once.
    timer = window.setTimeout(() => void load(), nudge === 0 ? 0 : SETTLE_MS)
    return () => {
      cancelled = true
      window.clearTimeout(timer)
    }
  }, [terminal, watching, nudge, current])

  const refresh = useCallback(() => setNudge((value) => value + 1), [])
  return { dialog: watching && read.watch === current ? read.dialog : null, refresh }
}
