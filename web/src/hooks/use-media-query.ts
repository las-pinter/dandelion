import { useSyncExternalStore } from 'react'

/** Below Tailwind's `md` breakpoint (48rem): the phone layout. */
export const PHONE_QUERY = '(max-width: 47.99rem)'

/** Whether `query` matches now; follows changes. False where there is no `matchMedia`. */
export function useMediaQuery(query: string): boolean {
  return useSyncExternalStore(
    (onChange) => {
      const list = typeof window.matchMedia === 'function' ? window.matchMedia(query) : null
      list?.addEventListener('change', onChange)
      return () => list?.removeEventListener('change', onChange)
    },
    () => (typeof window.matchMedia === 'function' ? window.matchMedia(query).matches : false),
    () => false,
  )
}
