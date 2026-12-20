import { act, renderHook } from '@testing-library/react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { useMediaQuery } from './use-media-query'

afterEach(() => {
  vi.unstubAllGlobals()
})

/** A `matchMedia` whose single answer the test flips. */
function stubMedia(initial: boolean) {
  let matches = initial
  const listeners = new Set<() => void>()
  vi.stubGlobal(
    'matchMedia',
    vi.fn((query: string) => ({
      media: query,
      get matches() {
        return matches
      },
      addEventListener: (_type: string, listener: () => void) => listeners.add(listener),
      removeEventListener: (_type: string, listener: () => void) => listeners.delete(listener),
    })),
  )
  return (next: boolean) => {
    matches = next
    for (const listener of listeners) listener()
  }
}

describe('useMediaQuery', () => {
  it('follows the query as it starts and stops matching', () => {
    const flip = stubMedia(true)
    const { result } = renderHook(() => useMediaQuery('(max-width: 47.99rem)'))
    expect(result.current).toBe(true)

    act(() => flip(false))

    expect(result.current).toBe(false)
  })

  it('reads false where the browser has no matchMedia', () => {
    vi.stubGlobal('matchMedia', undefined)
    const { result } = renderHook(() => useMediaQuery('(max-width: 47.99rem)'))
    expect(result.current).toBe(false)
  })
})
