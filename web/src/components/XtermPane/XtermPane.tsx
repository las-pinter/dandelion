import { useEffect, useRef } from 'react'
import type { FitAddon } from '@xterm/addon-fit'
import type { Terminal } from '@xterm/xterm'
import '@xterm/xterm/css/xterm.css'
import { resizeMessage } from '@/lib/terminal'

export interface XtermPaneProps {
  /** The socket that carries raw terminal bytes. */
  url: string
  /** False while the pane is hidden; becoming visible refits it. */
  active?: boolean
  /**
   * Watch only: keystrokes and resizes stay in the browser. Use this whenever
   * the terminal belongs to someone else.
   */
  readOnly?: boolean
  /** Called when the socket ends without ever opening, with the server's reason. */
  onClosedWithoutOpen?: (reason?: string) => void
  /**
   * Reopen a socket that closes after it opened, with a growing pause. Only
   * for a stream that outlives its socket (an agent's screen); a local shell
   * ends with its socket.
   */
  reconnect?: boolean
  /**
   * The smallest font, in px, a read-only pane shrinks to while it fits the
   * stream's columns. Columns that still do not fit are reached by scrolling
   * the pane sideways. Changing it refits without reopening the socket.
   */
  minFontSize?: number
}

/** Reads the theme colors xterm cannot inherit from CSS. */
function themeOf(element: HTMLElement) {
  const styles = getComputedStyle(element)
  const color = (name: string, fallback: string) => styles.getPropertyValue(name).trim() || fallback
  return {
    background: color('--background', '#f4f4f2'),
    foreground: color('--foreground', '#16181b'),
    cursor: color('--primary', '#1b1d20'),
    cursorAccent: color('--background', '#f4f4f2'),
    selectionBackground: color('--secondary', '#ececea'),
  }
}

/**
 * One xterm instance bound to one binary socket.
 *
 * xterm loads on demand. Binary frames are raw terminal bytes in both
 * directions; the pane asks the server for a size on connect and on every
 * resize, unless it is read-only. The server's last text frame is kept as the
 * reason a socket stopped: a socket that never opened reports it to the
 * parent, a later close writes it into the terminal and, with `reconnect`,
 * opens a new socket after a pause. Unmounting only closes the socket.
 */
export function XtermPane({
  url,
  active = true,
  readOnly = false,
  onClosedWithoutOpen,
  reconnect = false,
  minFontSize = MIN_FONT_SIZE,
}: XtermPaneProps) {
  const host = useRef<HTMLDivElement>(null)
  const fitter = useRef<FitAddon | null>(null)
  // Read at every fit, so a new floor needs no new socket; `refit` applies it
  // to the stream's size as soon as it changes.
  const floor = useRef(minFontSize)
  const refit = useRef<(() => void) | null>(null)
  // The callback is read through a ref: a parent that re-renders (typing in
  // its prompt box does) passes a new function each time, and that must not
  // reopen the socket and repaint the terminal.
  const closedWithoutOpen = useRef(onClosedWithoutOpen)

  useEffect(() => {
    closedWithoutOpen.current = onClosedWithoutOpen
  }, [onClosedWithoutOpen])

  useEffect(() => {
    const element = host.current
    if (!element) return
    let disposed = false
    let terminal: Terminal | null = null
    let socket: WebSocket | null = null
    let observer: ResizeObserver | null = null
    let themeWatch: MutationObserver | null = null
    let input: { dispose: () => void } | null = null
    let retry: ReturnType<typeof setTimeout> | undefined
    // A read-only pane follows the stream's own terminal size; this is it.
    let source: { cols: number; rows: number } | null = null
    let follow = true
    // The callback as it was when this socket opened: a late close must not
    // call the successor's callback (which may act on the new target).
    const notify = closedWithoutOpen.current

    const onScroll = () => {
      follow = element.scrollHeight - element.scrollTop - element.clientHeight < 24
    }
    element.addEventListener('scroll', onScroll)

    const start = async () => {
      const [{ Terminal: Xterm }, { FitAddon: Fit }] = await Promise.all([
        import('@xterm/xterm'),
        import('@xterm/addon-fit'),
      ])
      if (disposed) return

      const view = new Xterm({
        convertEol: true,
        cursorBlink: true,
        fontSize: 13,
        scrollback: 5000,
        theme: themeOf(element),
      })
      terminal = view
      const fit = new Fit()
      fitter.current = fit
      view.loadAddon(fit)
      view.open(element)
      fit.fit()

      const pin = () => {
        if (follow) element.scrollTop = element.scrollHeight
      }

      // The observe stream is the agent's own screen, drawn for the agent's
      // own width: cursor addressing only lands correctly at that size. Scale
      // the font so those columns fit the pane (never below the floor; the
      // remaining columns are reached by scrolling sideways), then keep the
      // live bottom in view instead of squeezing rows into a height that
      // cannot hold them.
      const adopt = (cols: number, rows: number) => {
        if (cols <= 0 || rows <= 0) return
        source = { cols, rows }
        let fontSize = view.options.fontSize || 13
        for (let pass = 0; pass < 3; pass += 1) {
          view.options.fontSize = fontSize
          const proposed = fit.proposeDimensions()
          if (!proposed || proposed.cols === cols) break
          // Columns per font size are inverse proportional: a smaller font
          // fits more of them.
          fontSize = Math.min(
            24,
            Math.max(floor.current, (fontSize * proposed.cols) / Math.max(1, cols)),
          )
        }
        view.options.fontSize = fontSize
        if (view.cols !== cols || view.rows !== rows) view.resize(cols, rows)
        pin()
      }
      refit.current = () => {
        if (source) adopt(source.cols, source.rows)
      }

      let everOpened = false
      let retries = 0

      const connect = () => {
        const ws = new WebSocket(url)
        socket = ws
        ws.binaryType = 'arraybuffer'
        let opened = false
        let openedAt = 0
        // Why this socket stopped, from the server's last text frame.
        let failure: string | undefined
        // The server answered with a refusal: it is up and will not attach.
        let refused = false

        ws.addEventListener('open', () => {
          if (disposed) return
          opened = true
          openedAt = Date.now()
          // A reconnected stream repaints the whole screen; clear the old one
          // so the two do not overlap.
          if (everOpened) view.reset()
          everOpened = true
          if (!readOnly) ws.send(resizeMessage(view.cols, view.rows))
        })
        ws.addEventListener('message', (event) => {
          if (disposed) return
          if (event.data instanceof ArrayBuffer) {
            view.write(new Uint8Array(event.data), pin)
            return
          }
          if (typeof event.data !== 'string') return
          const frame = parseFrame(event.data)
          if (!frame) return
          if (frame.type === 'error') {
            failure = frame.message ?? failure
            refused = true
          }
          if (frame.type === 'closed') failure = frame.reason ?? failure
          if (frame.type === 'resized' && readOnly && frame.cols && frame.rows) {
            adopt(frame.cols, frame.rows)
          }
        })
        ws.addEventListener('close', () => {
          if (!everOpened) {
            notify?.(failure)
            return
          }
          if (disposed) return
          if (!reconnect) {
            view.write(`\r\n${closeNote('connection closed', failure)}\r\n`)
            return
          }
          // A retry the server refused will not succeed on its own: stop and
          // say why. Anything else (a dropped network, a restart) is retried.
          if (!opened && refused) {
            view.write(`\r\n${closeNote('reconnect failed', failure)}\r\n`)
            return
          }
          // Only a socket that stayed up a while starts the pause over; one
          // that opens and dies at once keeps the pause growing.
          if (opened && Date.now() - openedAt >= STABLE_MS) retries = 0
          const delay = Math.min(MAX_RETRY_MS, 1000 * 2 ** retries)
          retries += 1
          if (opened) view.write(`\r\n${closeNote('connection closed', failure)}\r\n`)
          view.write(`[reconnecting in ${Math.round(delay / 1000)} s]\r\n`)
          retry = setTimeout(connect, delay)
        })
      }

      connect()

      if (!readOnly) {
        input = view.onData((data) => {
          if (socket?.readyState === WebSocket.OPEN) socket.send(new TextEncoder().encode(data))
        })
      }

      observer = new ResizeObserver(() => {
        if (element.offsetParent === null) return
        if (readOnly && source) {
          adopt(source.cols, source.rows)
          return
        }
        fit.fit()
        if (readOnly || socket?.readyState !== WebSocket.OPEN) return
        socket.send(resizeMessage(view.cols, view.rows))
      })
      observer.observe(element)

      // A theme flip rewrites the tokens on <html>; xterm keeps its own palette,
      // so it has to be read again or the pane stays on the old colours.
      themeWatch = new MutationObserver(() => {
        view.options.theme = themeOf(element)
      })
      themeWatch.observe(document.documentElement, {
        attributes: true,
        attributeFilter: ['class'],
      })
    }

    // One tick late, so React's development double-invoke mounts the socket
    // once instead of opening and closing it in the same commit.
    const timer = setTimeout(() => void start(), 0)

    return () => {
      disposed = true
      clearTimeout(timer)
      clearTimeout(retry)
      element.removeEventListener('scroll', onScroll)
      observer?.disconnect()
      themeWatch?.disconnect()
      input?.dispose()
      socket?.close()
      terminal?.dispose()
      fitter.current = null
      refit.current = null
    }
  }, [url, readOnly, reconnect])

  useEffect(() => {
    if (active) fitter.current?.fit()
  }, [active])

  useEffect(() => {
    floor.current = minFontSize
    refit.current?.()
  }, [minFontSize])

  return (
    <div
      ref={host}
      // xterm paints its background only one pane wide; columns reached by
      // scrolling sideways take the host's, which is the same token.
      className={readOnly ? 'h-full w-full overflow-auto bg-background' : 'h-full w-full'}
      data-testid="xterm-pane"
    />
  )
}

/** Below this the glyphs are unreadable even on a large screen. */
const MIN_FONT_SIZE = 8

/** The longest wait between two reconnect attempts. */
const MAX_RETRY_MS = 30_000
/** How long a socket must stay open before the reconnect pause starts over. */
const STABLE_MS = 10_000

/** A status line written into the terminal, with the server's reason if any. */
function closeNote(what: string, reason?: string): string {
  return reason ? `[${what}: ${reason}]` : `[${what}]`
}

/** One of the server's text frames: a size, or why the stream stopped. */
interface PaneFrame {
  type: string
  cols?: number
  rows?: number
  message?: string
  reason?: string
}

/** Parses a text frame, dropping anything that is not the expected shape. */
function parseFrame(text: string): PaneFrame | null {
  try {
    const value: unknown = JSON.parse(text)
    if (typeof value !== 'object' || value === null || !('type' in value)) return null
    const frame = value as Record<string, unknown>
    if (typeof frame.type !== 'string') return null
    return {
      type: frame.type,
      cols: typeof frame.cols === 'number' ? frame.cols : undefined,
      rows: typeof frame.rows === 'number' ? frame.rows : undefined,
      message: typeof frame.message === 'string' ? frame.message : undefined,
      reason: typeof frame.reason === 'string' ? frame.reason : undefined,
    }
  } catch {
    return null
  }
}
