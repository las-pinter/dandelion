import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { expect, test, type Locator, type Page } from '@playwright/test'

/**
 * The end-to-end spine: the real setup ceremony (a Chromium virtual
 * authenticator stands in for a platform passkey), the dashboard's live
 * stream, navigation, and password sign-in. Nothing is mocked except the
 * agents snapshot the layout test stubs, and the scratch data directory comes
 * from `just e2e`.
 *
 * The agent card's layout is covered with that stub; its transcript content
 * still needs a live Claude Code session, so the owner proves that by hand.
 */

const PASSWORD = 'dandelion e2e password'
const SERVER_LOG = fileURLToPath(new URL('../../target/e2e/server.log', import.meta.url))

test.describe.configure({ mode: 'serial' })

function setupUrl(): string {
  const printed = readFileSync(SERVER_LOG, 'utf8')
  const match = /Open: (\S+)/.exec(printed)
  if (!match?.[1]) throw new Error(`no setup link in ${SERVER_LOG}`)
  return match[1]
}

/** A user-verifying platform authenticator, so the real WebAuthn flow runs. */
async function addVirtualAuthenticator(page: Page) {
  const session = await page.context().newCDPSession(page)
  await session.send('WebAuthn.enable')
  await session.send('WebAuthn.addVirtualAuthenticator', {
    options: {
      protocol: 'ctap2',
      transport: 'internal',
      hasResidentKey: true,
      hasUserVerification: true,
      isUserVerified: true,
      automaticPresenceSimulation: true,
    },
  })
}

test('setup registers a passkey and a password, and the dashboard goes live', async ({ page }) => {
  await addVirtualAuthenticator(page)
  await page.goto(setupUrl())

  await page.getByRole('button', { name: 'Register a passkey' }).click()
  await expect(page.getByText('Passkey registered.')).toBeVisible()

  await page.getByLabel('At least 12 characters').fill(PASSWORD)
  await page.getByRole('button', { name: 'Set password' }).click()
  await expect(page.getByText('Password set.')).toBeVisible()

  await page.getByRole('button', { name: 'Finish setup' }).click()
  await expect(page).toHaveURL(/\/dashboard$/)
  await expect(page.getByRole('heading', { name: 'Dashboard' })).toBeVisible()

  // Live data: the CPU card shows a number once the first sample lands.
  const cpu = page.getByText('CPU', { exact: true }).locator('..')
  await expect(cpu.locator('span').first()).toHaveText(/\d/)

  // The dashboard's Agents panel links here too ("Open agents"), so the name
  // must match the nav link exactly.
  await page.getByRole('link', { name: 'Agents', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Agents', level: 1 })).toBeVisible()

  await page.getByRole('link', { name: 'Processes' }).click()
  await expect(page.getByRole('heading', { name: 'Processes', level: 1 })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Refresh' })).toBeVisible()
})

test('the app runs under its policy and keeps a saved theme', async ({ page }) => {
  const violations: string[] = []
  page.on('console', (message) => {
    if (message.type() === 'error') violations.push(message.text())
  })

  const response = await page.goto('/')
  expect(response?.headers()['referrer-policy']).toBe('no-referrer')
  expect(response?.headers()['x-content-type-options']).toBe('nosniff')
  const policy = response?.headers()['content-security-policy'] ?? ''
  expect(policy).toContain("font-src 'self' data:")
  expect(policy).toContain("connect-src 'self';")
  expect(policy).toContain("form-action 'self'")

  await page.evaluate(() => localStorage.setItem('dandelion-theme', 'light'))
  await page.reload()
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'light')
  expect(violations.filter((text) => text.includes('Content Security Policy'))).toEqual([])
})

test('an unauthenticated visitor signs in with the password', async ({ page }) => {
  await page.goto('/')
  await expect(page).toHaveURL(/\/login$/)

  await page.getByLabel('Password').fill(PASSWORD)
  await page.getByRole('button', { name: 'Sign in' }).click()

  await expect(page.getByRole('heading', { name: 'Dashboard' })).toBeVisible()

  // The palette is keyboard-first, so its search field has to show focus too.
  await page.keyboard.press('Control+k')
  const search = page.getByPlaceholder('Search pages and actions…')
  await expect(search).toBeFocused()
  await expect
    .poll(() =>
      search.evaluate((element) => {
        const wrapper = element.closest('[data-slot="input-group"]')
        const style = getComputedStyle(wrapper ?? element)
        return `${style.outlineStyle} ${style.outlineWidth}`
      }),
    )
    .toBe('solid 2px')
})

/** Answers `/api/agents` with one synthetic agent, so no backend is needed. */
async function stubAgents(page: Page, blocked: 'question' | null, cwd = '/tmp') {
  await page.route('**/api/agents', async (route) => {
    if (route.request().method() !== 'GET') return route.continue()
    const response = await route.fetch()
    const body = (await response.json()) as Record<string, unknown>
    body.available = true
    body.backend = { kind: 'herdr-core', detail: null }
    body.agents = [
      {
        id: 'stub1',
        title: 'stub agent',
        cwd,
        labels: {},
        agent_kind: 'claude-code',
        agent_state: {
          state: blocked ? 'blocked' : 'working',
          blocked_reason: blocked,
          progress: null,
        },
        lifecycle: 'live',
        created_ms: 1_700_000_000_000,
        exit_code: null,
        finished_reason: null,
      },
    ]
    body.claude = [
      {
        terminal: 'stub1',
        sessionId: '0f3c2b1a-aaaa-bbbb-cccc-0123456789ab',
        cwd,
        name: 'stub',
        agent: null,
        version: '2.1.330',
        status: 'waiting',
        waitingFor: 'input needed',
        updatedAt: 1_795_372_085_544,
        usage: {
          sessionId: '0f3c2b1a-aaaa-bbbb-cccc-0123456789ab',
          models: [],
          tokens: {
            inputTokens: 96,
            outputTokens: 39_430,
            cacheReadInputTokens: 3_233_619,
            cacheCreationInputTokens: 129_107,
          },
          costUsd: 0.42,
          unpricedModels: [],
          messages: 41,
        },
      },
    ]
    await route.fulfill({ response, json: body })
  })
}

/** The card's bottom must never sit above its composer's bottom. */
async function expectInside(composer: Locator) {
  const cardBox = await composer.locator('xpath=ancestor::section[1]').boundingBox()
  const composerBox = await composer.boundingBox()
  if (!cardBox || !composerBox) throw new Error('the card or the composer has no box')
  expect(composerBox.y + composerBox.height).toBeLessThanOrEqual(cardBox.y + cardBox.height + 1)
}

test('the agent card holds its composer at every size', async ({ page }) => {
  await page.goto('/')
  await expect(page).toHaveURL(/\/login$/)
  await page.getByLabel('Password').fill(PASSWORD)
  await page.getByRole('button', { name: 'Sign in' }).click()
  await expect(page.getByRole('heading', { name: 'Dashboard' })).toBeVisible()

  const sizes = [
    { width: 1280, height: 900 },
    { width: 844, height: 390 },
    { width: 768, height: 600 },
    { width: 390, height: 844 },
    { width: 360, height: 800 },
  ]

  // Reduced motion makes the selection scroll jump instead of animate, so the
  // measurements below never race a running animation.
  await page.emulateMedia({ reducedMotion: 'reduce' })
  const card = page
    .locator('section')
    .filter({ has: page.getByRole('button', { name: 'Full screen' }) })

  // Picking the row is what brings the card to the top of the page.
  const select = async () => {
    await page.goto('/agents')
    await page.getByRole('button', { name: 'stub agent' }).click()
    // The session's meta row is what makes the card tall enough for this test
    // to mean anything, so it has to be there before anything is measured. A
    // phone folds it into one summary line.
    await expect(
      page
        .getByText('Claude session')
        .or(card.locator('summary'))
        .filter({ visible: true })
        .first(),
    ).toBeVisible()
    await expect.poll(async () => (await card.boundingBox())?.y ?? -1).toBeLessThanOrEqual(70)
  }

  // A question: the answer bar is the tallest thing the card holds.
  await stubAgents(page, 'question')
  for (const size of sizes) {
    await page.setViewportSize(size)
    await select()
    await expect(page.getByRole('form', { name: 'Answer the question' })).toBeVisible()
    await expectInside(page.getByRole('form', { name: 'Answer the question' }))
  }

  // A working agent: the prompt form, which must also sit inside the card and
  // — on a full screen — inside the viewport.
  await stubAgents(page, null)
  for (const size of sizes) {
    await page.setViewportSize(size)
    await select()
    const send = page.getByRole('button', { name: 'Send' })
    await expect(send).toBeVisible()
    await expectInside(send.locator('xpath=ancestor::form[1]'))
    if (size.height >= 900) {
      const box = await send.boundingBox()
      if (!box) throw new Error('Send has no box')
      expect(box.y + box.height).toBeLessThanOrEqual(size.height)
    }
  }

  // A phone shows one pane at a time, and that pane gets most of the screen.
  await page.setViewportSize({ width: 412, height: 839 })
  await select()
  // In the card the header and the bars keep a share; full screen hands
  // nearly all of it to the pane.
  const log = page.getByRole('log', { name: 'Transcript' })
  expect((await log.boundingBox())?.height ?? 0).toBeGreaterThanOrEqual(839 * 0.45)
  await page.getByRole('button', { name: 'Terminal', exact: true }).click()
  await expect(log).toBeHidden()
  const pane = page.getByTestId('xterm-pane')
  expect((await pane.boundingBox())?.height ?? 0).toBeGreaterThanOrEqual(839 * 0.45)
  await page.getByRole('button', { name: 'Full screen' }).click()
  expect((await pane.boundingBox())?.height ?? 0).toBeGreaterThanOrEqual(839 * 0.6)
  await page.getByRole('button', { name: 'Chat', exact: true }).click()
  expect((await log.boundingBox())?.height ?? 0).toBeGreaterThanOrEqual(839 * 0.6)
})

/**
 * A touch phone: the agent list fits the width with a long folder, and every
 * button a finger can reach in the list and the card is at least 40 px tall.
 */
test.describe('agents on a touch phone', () => {
  test.use({ hasTouch: true, viewport: { width: 412, height: 839 } })

  test('the list fits and every control takes a finger', async ({ page }) => {
    await page.goto('/')
    await expect(page).toHaveURL(/\/login$/)
    await page.getByLabel('Password').fill(PASSWORD)
    await page.getByRole('button', { name: 'Sign in' }).click()
    await expect(page.getByRole('heading', { name: 'Dashboard' })).toBeVisible()
    expect(await page.evaluate(() => matchMedia('(pointer: coarse)').matches)).toBe(true)

    const folder = '/home/dev/projects/a-rather-long-workspace-name/with/several/nested/folders'
    const heights = (locator: Locator) =>
      locator
        .filter({ visible: true })
        .evaluateAll((elements) =>
          elements.map(
            (element) =>
              `${element.textContent?.trim() || element.getAttribute('aria-label')}: ${element.getBoundingClientRect().height}`,
          ),
        )
    const short = (rows: string[]) => rows.filter((row) => Number(row.split(': ').pop()) < 39.5)

    for (const blocked of ['question', null] as const) {
      await stubAgents(page, blocked, folder)
      await page.goto('/agents')
      const table = page.getByRole('table', { name: 'Live agents' })
      await expect(table.getByText(folder)).toBeVisible()
      // The table scrolls inside its own box, so that box is what must not
      // be wider than the screen gives it.
      const overflow = await table.evaluate((element) => {
        const box = element.parentElement
        return box ? box.scrollWidth - box.clientWidth : 1
      })
      expect(overflow).toBeLessThanOrEqual(0)
      expect(
        await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth),
      ).toBeLessThanOrEqual(0)
      expect(short(await heights(table.getByRole('button')))).toEqual([])

      await page.getByRole('button', { name: 'stub agent' }).click()
      const card = page
        .locator('section')
        .filter({ has: page.getByRole('button', { name: 'Full screen' }) })
      await expect(card.getByRole('group', { name: 'Pane' })).toBeVisible()
      expect(short(await heights(card.getByRole('button')))).toEqual([])
      // Taller buttons must not push the bar under the card's border.
      const bar = blocked
        ? page.getByRole('form', { name: 'Answer the question' })
        : page.getByRole('button', { name: 'Send' }).locator('xpath=ancestor::form[1]')
      await expectInside(bar)
    }
  })
})

test('a document renders in an opaque-origin sandbox that cannot reach the API', async ({
  page,
}) => {
  await page.goto('/')
  await expect(page).toHaveURL(/\/login$/)
  await page.getByLabel('Password').fill(PASSWORD)
  await page.getByRole('button', { name: 'Sign in' }).click()
  await expect(page.getByRole('heading', { name: 'Dashboard' })).toBeVisible()

  await page.goto('/documents')
  await expect(page.getByRole('heading', { name: 'Probe visuals' })).toBeVisible()

  // HTML documents go through the sandboxed frame; the fixture page tries a
  // public API route and reports its own verdict from inside the frame.
  await page.getByRole('button', { name: /Sandbox probe/ }).click()
  const frame = page.locator('iframe')
  await expect(frame).toHaveAttribute('sandbox', 'allow-scripts')
  await expect(frame).toHaveAttribute('sandbox', /^(?!.*allow-same-origin).*$/)
  await expect(page.frameLocator('iframe').getByTestId('verdict')).toHaveText('BLOCKED')

  // The route itself answers with the CSP that creates the opaque origin.
  const response = await page.request.get(
    '/api/documents/probe-visuals/file?path=d%2Fsandbox-probe.html',
  )
  const policy = response.headers()['content-security-policy'] ?? ''
  expect(policy).toContain('sandbox allow-scripts')
  expect(policy).not.toContain('allow-same-origin')
  expect(policy).toContain("connect-src 'none'")

  // Markdown renders in the app instead of a frame.
  await page.getByRole('button', { name: /Probe notes/ }).click()
  await expect(page.getByRole('heading', { name: 'Probe notes', level: 1 })).toBeVisible()
  await expect(page.locator('iframe')).toHaveCount(0)
})

test('a document reads on a phone', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('/')
  await expect(page).toHaveURL(/\/login$/)
  await page.getByLabel('Password').fill(PASSWORD)
  await page.getByRole('button', { name: 'Sign in' }).click()
  await expect(page.getByRole('heading', { name: 'Dashboard' })).toBeVisible()

  await page.goto('/documents')
  await page.getByRole('button', { name: /Sandbox probe/ }).click()

  const frame = page.locator('iframe')
  await expect(frame).toBeVisible()
  await expect(page.frameLocator('iframe').getByTestId('verdict')).toHaveText('BLOCKED')

  // The list sits above the viewer, the viewer keeps a readable height, and
  // the page never scrolls sideways.
  const list = await page.getByRole('region', { name: 'Probe visuals' }).boundingBox()
  const viewer = await frame.boundingBox()
  if (!list || !viewer) throw new Error('the list or the viewer has no box')
  expect(list.y + list.height).toBeLessThanOrEqual(viewer.y + 1)
  expect(viewer.height).toBeGreaterThanOrEqual(300)

  const sideways = await page.evaluate(
    () => document.documentElement.scrollWidth - window.innerWidth,
  )
  expect(sideways).toBeLessThanOrEqual(0)
})

/**
 * A fresh browser with a dark OS and no saved choice: the pre-paint script
 * has to pick the OS theme, and a focused control has to show its outline
 * (the tokens set `outline-2`; a stray `outline-none` once defeated it).
 */
test.describe('theme and focus', () => {
  test.use({ colorScheme: 'dark' })

  test('a fresh visit follows the OS and a focused control keeps its outline', async ({ page }) => {
    await page.goto('/login')
    await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark')

    const outline = (locator: Locator) =>
      locator.evaluate((element) => {
        const style = getComputedStyle(element)
        return `${style.outlineStyle} ${style.outlineWidth}`
      })

    const password = page.getByLabel('Password')
    await password.focus()
    await expect.poll(() => outline(password)).toBe('solid 2px')

    await page.keyboard.press('Tab')
    const signIn = page.getByRole('button', { name: 'Sign in' })
    await expect(signIn).toBeFocused()
    await expect.poll(() => outline(signIn)).toBe('solid 2px')
  })
})
