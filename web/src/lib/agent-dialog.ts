/**
 * Reads a Claude Code dialog off the agent's visible screen.
 *
 * Claude Code writes a pending question to its transcript only after it is
 * answered, so the screen is the one place the options exist while the agent
 * waits. The layout is Claude Code's own (docs/tech/claude-question-dialog.md):
 * the parser recognises the numbered rows and the key-hint footer and returns
 * null for anything else, so the caller can fall back to plain keys.
 */

export interface DialogOption {
  /** The number key that picks the option. */
  number: number
  label: string
  /** The indented line under the label, when there is one. */
  description?: string
  /** A multi-select option's box: true when ticked. */
  checked?: boolean
  /** The free-text entry ("Type something else"). */
  other?: boolean
}

export interface DialogTab {
  header: string
  /** Answered already (the tab shows a tick). */
  done: boolean
}

export type AgentDialog =
  | {
      kind: 'question'
      /** The question tabs of a multi-question dialog; empty for one question. */
      tabs: DialogTab[]
      /** The single question's header (`Ask · <header>`). */
      header?: string
      question: string
      multiSelect: boolean
      options: DialogOption[]
      /** The free-text row is open for typing. */
      typing: boolean
    }
  | {
      kind: 'submit'
      /** One `question: answer` line per question. */
      summary: string[]
      options: DialogOption[]
    }
  | {
      kind: 'permission'
      /** The tool line, such as `Bash command`. */
      tool: string
      description?: string
      /** The command or path, line by line. */
      detail: string[]
      question: string
      options: DialogOption[]
    }

const OPTION = /^\s*(?:❯\s*)?(\d+)\.\s+(?:\[([ ✔])\]\s+)?(.*?)\s*$/
const RULE = /^[─━]{8,}\s*$/
const DASHED = /^\s*╌{8,}\s*$/
const OTHER = 'Type something else'

function optionRow(line: string): { number: number; label: string; checked?: boolean } | null {
  const match = OPTION.exec(line)
  if (!match?.[1] || match[3] === undefined) return null
  return {
    number: Number(match[1]),
    label: match[3],
    checked: match[2] === undefined ? undefined : match[2] === '✔',
  }
}

/** Numbered rows from `start`, each with the indented line below it. */
function readOptions(lines: string[], start: number): DialogOption[] {
  const options: DialogOption[] = []
  for (let index = start; index < lines.length; index += 1) {
    const line = lines[index] ?? ''
    const row = optionRow(line)
    if (row) {
      options.push({
        number: row.number,
        label: row.label,
        ...(row.checked === undefined ? {} : { checked: row.checked }),
        ...(row.label === OTHER ? { other: true } : {}),
      })
      continue
    }
    const text = line.trim()
    const last = options[options.length - 1]
    // A description is indented under its option; `Next` closes the list.
    if (last && text !== '' && text !== 'Next' && last.description === undefined && !last.other) {
      last.description = text
    }
  }
  return options
}

/** True when the rows are numbered 1, 2, 3, … with nothing skipped. */
function numbered(options: DialogOption[]): boolean {
  return options.length > 0 && options.every((option, index) => option.number === index + 1)
}

function parseQuestion(lines: string[]): AgentDialog | null {
  const askAt = lines.findLastIndex((line) => /^\s*Ask(\s|$)/.test(line))
  if (askAt < 0) return null
  const ask = (lines[askAt] ?? '').trim()
  const body = lines.slice(askAt + 1)
  const footer = body[body.length - 1] ?? ''
  const rows = body.slice(0, -1)

  let header: string | undefined
  let tabs: DialogTab[] = []
  if (ask.startsWith('Ask · ')) {
    header = ask.slice('Ask · '.length).trim()
  } else {
    tabs = ask
      .slice(3)
      .trim()
      .split(/\s{2,}/)
      .filter((name) => name !== '' && name !== 'Submit')
      .map((name) => ({ header: name.replace(/\s*✔$/, ''), done: name.endsWith('✔') }))
  }

  const firstOption = rows.findIndex((line) => optionRow(line) !== null)
  if (firstOption < 0) return null
  const options = readOptions(rows, firstOption)
  if (!numbered(options)) return null

  if (options.some((option) => option.label === 'Submit answers')) {
    const summary = rows
      .slice(0, firstOption)
      .map((line) => line.trim().replace(/\s{2,}/g, ' '))
      .filter((line) => line !== '')
    return { kind: 'submit', summary, options }
  }

  const question = rows
    .slice(0, firstOption)
    .map((line) => line.trim())
    .filter((line) => line !== '')
    .join(' ')
  if (question === '') return null
  return {
    kind: 'question',
    tabs,
    ...(header === undefined ? {} : { header }),
    question,
    multiSelect: options.some((option) => option.checked !== undefined),
    options,
    typing: footer.includes('enter to submit'),
  }
}

function parsePermission(lines: string[]): AgentDialog | null {
  const askAt = lines.findLastIndex((line) => line.trim() === 'Do you want to proceed?')
  if (askAt < 0) return null
  const ruleAt = lines.slice(0, askAt).findLastIndex((line) => RULE.test(line))
  const head = lines.slice(ruleAt + 1, askAt).map((line) => line.trimEnd())
  const dashes = head.flatMap((line, index) => (DASHED.test(line) ? [index] : []))
  const top = head.slice(0, dashes[0] ?? head.length).filter((line) => line.trim() !== '')
  const tool = top[0]?.trim()
  if (!tool) return null
  const detail =
    dashes.length >= 2
      ? head
          .slice((dashes[0] ?? 0) + 1, dashes[1])
          .map((line) => line.trim())
          .filter((line) => line !== '')
      : []
  const rows = lines.slice(askAt + 1, -1)
  const options = readOptions(rows, 0).map(({ number, label }) => ({ number, label }))
  if (!numbered(options)) return null
  const description = top.slice(1).join(' ').trim()
  return {
    kind: 'permission',
    tool,
    ...(description === '' ? {} : { description }),
    detail,
    question: 'Do you want to proceed?',
    options,
  }
}

/** The dialog at the bottom of `screen`, or null when none is recognised. */
export function parseAgentDialog(screen: string): AgentDialog | null {
  const lines = screen.split('\n').map((line) => line.replace(/\s+$/, ''))
  while (lines.length > 0 && (lines[lines.length - 1] ?? '') === '') lines.pop()
  const footer = lines[lines.length - 1] ?? ''
  // Every dialog ends in a key-hint footer that offers Escape.
  if (!footer.includes('esc to cancel')) return null
  // The dialog is the newest of the two markers; an older one is scrollback.
  const askAt = lines.findLastIndex((line) => /^\s*Ask(\s|$)/.test(line))
  const proceedAt = lines.findLastIndex((line) => line.trim() === 'Do you want to proceed?')
  return proceedAt > askAt ? parsePermission(lines) : parseQuestion(lines)
}
