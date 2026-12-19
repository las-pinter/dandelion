import { createContext } from 'react'

/** Re-pins the list to the newest record after content above it grows. */
export const PinToBottom = createContext<() => void>(() => undefined)
