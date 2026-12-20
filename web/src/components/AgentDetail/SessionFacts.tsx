import type { ClaudeSummary } from '@/lib/agents'
import { cn } from '@/lib/utils'

/** The Claude session behind an agent: id, model, tokens, cost, and what it waits for. */
export function SessionFacts({
  session,
  className,
}: {
  session: ClaudeSummary
  className?: string
}) {
  return (
    <dl className={cn('flex flex-wrap items-baseline gap-x-4 gap-y-1 text-xs', className)}>
      <div className="flex min-w-0 items-baseline gap-1.5">
        <dt className="text-muted-foreground">Claude session</dt>
        <dd className="truncate font-mono" title={session.sessionId}>
          {session.sessionId.slice(0, 8)}
        </dd>
      </div>
      <div className="flex min-w-0 items-baseline gap-1.5">
        <dt className="text-muted-foreground">Model</dt>
        <dd className="truncate">{session.model}</dd>
      </div>
      <div className="flex items-baseline gap-1.5">
        <dt className="text-muted-foreground">Tokens</dt>
        <dd className="tabular-nums">{session.tokens}</dd>
      </div>
      <div className="flex items-baseline gap-1.5">
        <dt className="text-muted-foreground">Est. cost</dt>
        <dd className="tabular-nums">{session.cost}</dd>
      </div>
      {session.waiting && (
        <div className="flex items-baseline gap-1.5">
          <dt className="text-muted-foreground">Waiting for</dt>
          <dd>{session.waiting}</dd>
        </div>
      )}
    </dl>
  )
}
