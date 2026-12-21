import { memo, useContext, useState } from 'react'
import ReactMarkdown, { type Components } from 'react-markdown'
import remarkGfm from 'remark-gfm'
import { Button } from '@/components/ui/button'
import { safeImageSource } from '@/lib/transcript'
import { PinToBottom } from './pin-to-bottom'

/** Rendered markdown; raw HTML never reaches the DOM. */
const MARKDOWN_COMPONENTS: Components = {
  a: ({ href, children }) => (
    <a className="underline" href={href} target="_blank" rel="noopener noreferrer">
      {children}
    </a>
  ),
  img: TranscriptImage,
}

/**
 * An https image that loads only when the owner asks: agent output picks the
 * URL, and loading it would tell that host the page is open. It re-pins the
 * list once it grows into place.
 */
function TranscriptImage({ src, alt }: { src?: string | Blob; alt?: string }) {
  const pin = useContext(PinToBottom)
  const [requested, setRequested] = useState(false)
  const safe = typeof src === 'string' ? safeImageSource(src) : null
  if (!safe) {
    return <span className="text-muted-foreground">[{alt ?? 'image'}]</span>
  }
  if (!requested) {
    return (
      <Button type="button" variant="outline" size="sm" onClick={() => setRequested(true)}>
        Load image{alt ? ` “${alt}”` : ''} from {safe.host}
      </Button>
    )
  }
  return (
    <img
      className="h-auto max-h-80 max-w-full rounded object-contain"
      src={safe.src}
      alt={alt ?? ''}
      loading="lazy"
      decoding="async"
      referrerPolicy="no-referrer"
      onLoad={pin}
    />
  )
}

/** A transcript text block as markdown. */
export const Markdown = memo(function Markdown({ text }: { text: string }) {
  return (
    <div className="max-w-none break-words text-sm leading-relaxed [&_a]:underline [&_code]:rounded [&_code]:bg-muted [&_code]:px-1 [&_code]:py-0.5 [&_code]:text-xs [&_h1]:mb-2 [&_h1]:text-base [&_h1]:font-semibold [&_h2]:mb-2 [&_h2]:text-sm [&_h2]:font-semibold [&_ol]:mb-2 [&_ol]:list-decimal [&_ol]:pl-5 [&_p]:mb-2 [&_pre]:mb-2 [&_pre]:overflow-x-auto [&_pre]:rounded [&_pre]:bg-muted [&_pre]:p-2 [&_ul]:mb-2 [&_ul]:list-disc [&_ul]:pl-5">
      <ReactMarkdown remarkPlugins={[remarkGfm]} components={MARKDOWN_COMPONENTS}>
        {text}
      </ReactMarkdown>
    </div>
  )
})
