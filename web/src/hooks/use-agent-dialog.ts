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
  /**
   * A read of this watch has come back, so a null `dialog` means the screen
   * shows none, not that it is still unknown.
   */
  loaded: boolean
  /** Reads the screen again shortly, after a key changed the dialog. */
  refresh: () => void
  /**
   * Reads the screen now and resolves to whether it still shows `expected`.
   * A choice is sent only after this: a poll can be two seconds old, and a
   * key meant for one prompt must not answer a different one.
   */
  confirm: (expected: AgentDialog) => Promise<boolean>
}

/**
 * Reads and parses one agent's visible screen; null when nothing is
 * recognised. Throws when the read fails, an error response included, so a
 * failure is never mistaken for a screen without a dialog.
 */
async function readDialog(terminal: string): Promise<AgentDialog | null> {
  const { data } = await api.GET('/api/agents/{terminal}/screen', {
    params: { path: { terminal } },
  })
  if (!data) throw new Error('the screen could not be read')
  return parseAgentDialog(data.text)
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
        const dialog = await readDialog(terminal)
        if (!cancelled) setRead({ watch: current, dialog })
      } catch {
        // A failed read says nothing about the screen: the last dialog stays,
        // and the next poll tries again. With no read yet there is nothing to
        // keep, and the card cannot help, so it counts as "no dialog".
        if (!cancelled) {
          setRead((last) => (last.watch === current ? last : { watch: current, dialog: null }))
        }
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

  const confirm = useCallback(
    async (expected: AgentDialog) => {
      let dialog: AgentDialog | null
      try {
        dialog = await readDialog(terminal)
      } catch {
        return false
      }
      const same = JSON.stringify(dialog) === JSON.stringify(expected)
      // A changed screen replaces the card, so the next tap sees it.
      if (!same) setRead({ watch: current, dialog })
      return same
    },
    [terminal, current],
  )

  const fresh = watching && read.watch === current
  return {
    dialog: fresh ? read.dialog : null,
    loaded: fresh,
    refresh,
    confirm,
  }
}
