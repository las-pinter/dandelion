import '@testing-library/jest-dom/vitest'
import { cleanup } from '@testing-library/react'
import { afterEach } from 'vitest'

// The page's hub socket is shared module state, and the last hook to leave
// closes it one tick later. Unmount every test's hooks now and let that close
// run, so a test never inherits the previous test's socket.
afterEach(async () => {
  cleanup()
  await new Promise((resolve) => setTimeout(resolve, 0))
})
