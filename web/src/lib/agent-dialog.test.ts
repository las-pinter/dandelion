import { describe, expect, it } from 'vitest'
import { parseAgentDialog } from './agent-dialog'
import { screens } from './agent-dialog.fixtures'

describe('parseAgentDialog', () => {
  it('reads a single question with its options and descriptions', () => {
    expect(parseAgentDialog(screens.single)).toEqual({
      kind: 'question',
      tabs: [],
      header: 'Fruit',
      question: 'Pick a fruit',
      multiSelect: false,
      typing: false,
      options: [
        { number: 1, label: 'Apple', description: 'Red' },
        { number: 2, label: 'Banana', description: 'Yellow' },
        { number: 3, label: 'Cherry', description: 'Small' },
        { number: 4, label: 'Type something else', other: true },
      ],
    })
  })

  it('reads the tabs and ticked boxes of a multi-select question', () => {
    expect(parseAgentDialog(screens.multi)).toEqual({
      kind: 'question',
      tabs: [
        { header: 'Colors', done: true },
        { header: 'Size', done: false },
      ],
      question: 'Pick colors',
      multiSelect: true,
      typing: false,
      options: [
        { number: 1, label: 'Red', description: 'Red', checked: true },
        { number: 2, label: 'Green', description: 'Green', checked: false },
        { number: 3, label: 'Blue', description: 'Blue', checked: true },
        { number: 4, label: 'Type something else', checked: false, other: true },
      ],
    })
  })

  it('notices the free-text row is open for typing', () => {
    const dialog = parseAgentDialog(screens.typing)
    expect(dialog).toMatchObject({ kind: 'question', question: 'Pick a size', typing: true })
  })

  it('reads the submit step with its summary', () => {
    expect(parseAgentDialog(screens.submit)).toEqual({
      kind: 'submit',
      summary: ['Colors: Red, Blue', 'Size: Medium please'],
      options: [
        { number: 1, label: 'Submit answers' },
        { number: 2, label: 'Cancel' },
      ],
    })
  })

  it('reads a permission prompt with its command', () => {
    expect(parseAgentDialog(screens.permission)).toEqual({
      kind: 'permission',
      tool: 'Bash command',
      description: 'Create empty spike-file.txt in working directory',
      detail: ['touch spike-file.txt'],
      question: 'Do you want to proceed?',
      options: [
        { number: 1, label: 'Yes' },
        { number: 2, label: 'Yes, and always allow access to /work/spike from this project' },
        {
          number: 3,
          label: 'Yes, and switch to auto mode · auto mode handles these prompts for you',
        },
        { number: 4, label: 'No' },
      ],
    })
  })

  it('recognises nothing on a screen without a dialog', () => {
    expect(parseAgentDialog(screens.idle)).toBeNull()
    expect(parseAgentDialog(screens.trust)).toBeNull()
  })

  it('refuses rows that are not numbered in order', () => {
    expect(parseAgentDialog(screens.single.replace('3. Cherry', '5. Cherry'))).toBeNull()
  })
})
