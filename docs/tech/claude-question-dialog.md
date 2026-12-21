# Claude Code question and permission dialogs

Verified on 2026-12-19 against Claude Code 2.1.353 running under herdr-core
0.1.19, by driving a scratch agent with `hc send`, `hc keys`, and `hc read`
(screen only, `lines: 0`).

## Where the pending question lives

- **Not in the transcript.** While an `AskUserQuestion` dialog is open, the
  session JSONL holds the user's prompt and no assistant entry: the
  assistant's `tool_use` is written only after the dialog is answered (checked
  again 35 s after the dialog opened). A question card cannot read the
  options from the transcript.
- **On the screen.** `GET /api/agents/{terminal}/screen` (herdr-core
  `terminal.read` with `lines: 0`) returns the dialog text. Reading the
  visible screen sends no input.
- **A permission prompt's tool call is in the transcript** before the answer,
  and herdr-core's status carries a summary:
  `{"kind":"permission","msg":"approve Bash: touch spike-file.txt","state":"blocked"}`.

## Single-select question

```
  Ask · Fruit
  Pick a fruit
  ❯ 1. Apple
       Red
    2. Banana
       Yellow
    3. Cherry
       Small
    4. Type something else
  ↑/↓ to navigate · enter to select · esc to cancel
```

- Header line: `Ask · <header>`; then the question; then numbered options,
  each with an indented description line; the last option is always
  `Type something else`; a footer of key hints.
- **Pressing the option's number selects it and submits at once** (`2` gave
  `Pick a fruit → Banana`). Up/Down plus Enter also works.

## Several questions, multi-select

```
  Ask  Colors   Size   Submit
  Pick colors
  ❯ 1. [ ] Red
           Red
    2. [ ] Green
           Green
    3. [ ] Blue
           Blue
    4. [ ] Type something else
       Next
  ↑/↓ to navigate · ←/→ to switch · space to toggle · esc to cancel
```

- With more than one question the header line is a tab bar:
  `Ask  <header 1>   <header 2>   Submit`; an answered tab gains `✔`.
- Multi-select options show `[ ]` / `[✔]`. **A number key toggles** that
  option (`1` then `3` checked Red and Blue); `→` moves to the next tab.
- A single-select question inside a multi-question dialog: the number key
  selects and moves on to the next tab.

## Free text ("Type something else")

- Selecting the last option (its number, or the cursor on it) turns the row
  into a text field; the footer becomes
  `↑/↓ to navigate · enter to submit · ctrl+g to edit in Vim · esc to cancel`.
- Typed text then Enter answers that question with the text. Dandelion's
  `answer` action (a forced `terminal.send`, which pastes and presses Enter)
  did this: `Pick a size → Medium please`.

## Submit tab

```
  Ask  Colors ✔   Size ✔   Submit
  Colors:  Red, Blue
  Size:    Medium please
  ❯ 1. Submit answers
    2. Cancel
  ↑/↓ to navigate · ←/→ to switch · enter to select · esc to cancel
```

- `1` submits. The transcript's `tool_result` then records
  `"answers":{"Pick colors":"Red, Blue","Pick a size":"Medium please"}`.

## Permission prompt

```
 Bash command
 Create empty spike-file.txt in working directory
╌╌╌╌╌╌╌╌╌╌
 touch spike-file.txt
╌╌╌╌╌╌╌╌╌╌
 Do you want to proceed?
 ❯ 1. Yes
   2. Yes, and always allow access to <folder> from this project
   3. Yes, and switch to auto mode · auto mode handles these prompts for you
   4. No
 tab to amend · ctrl+x r to report unwanted prompt · esc to cancel
```

- Tool name line, a description, the command between dashed rules, the
  question, numbered options, a footer.
- **A number key picks the option** (`4` denied it: "Interrupted · What should
  Claude do instead?"). Enter takes the highlighted option (`1. Yes`), Escape
  cancels; Dandelion's approve and deny actions send those.

## Folder trust prompt (first start in a new folder)

```
 Trust this folder?
 <folder>
 ❯ 1. No, exit
   2. Yes, I trust this folder
 enter to confirm · esc to cancel
```

Here the highlighted default is **No**: Enter exits. Down then Enter trusts.

## Fragility

The layout is Claude Code's own UI and changes between versions. A parser
must recognise the footer and the numbered rows, refuse anything else, and
fall back to plain keys.
