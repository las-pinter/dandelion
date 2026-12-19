import { StatusPill } from '@/components/StatusPill/StatusPill'
import {
  agentLabel,
  blockedLabel,
  claudeLabel,
  claudeUiStatus,
  uiStatus,
  type AgentInfo,
  type ClaudeAgent,
} from '@/lib/agents'
import { PHONE_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import { SELECT_ROW_CLASS } from '@/lib/row-control'
import { cn } from '@/lib/utils'

export interface AgentListProps {
  agents: AgentInfo[]
  /** Claude sessions outside herdr; they are listed but cannot be controlled. */
  unmanaged?: ClaudeAgent[]
  /** The agent whose pane is open, if any. */
  selectedId: string | null
  onSelect: (id: string) => void
}

/** Every agent the backend reports, with its state and working directory. */
export function AgentList({ agents, unmanaged = [], selectedId, onSelect }: AgentListProps) {
  // A phone drops the Directory column and shows the folder under the name,
  // so the state column is never cut off.
  const phone = useMediaQuery(PHONE_QUERY)
  return (
    <div className="overflow-x-auto">
      <table className={cn('w-full text-left text-sm', !phone && 'min-w-[40rem]')}>
        <caption className="sr-only">Live agents</caption>
        <thead className="bg-muted/60 text-xs font-medium text-muted-foreground">
          <tr className="border-b">
            <th scope="col" className="py-2 pr-3 font-medium">
              Agent
            </th>
            <th scope="col" className="py-2 pr-3 font-medium">
              State
            </th>
            {!phone && (
              <th scope="col" className="py-2 font-medium">
                Directory
              </th>
            )}
          </tr>
        </thead>
        <tbody className="divide-y">
          {agents.map((agent) => (
            <tr
              key={agent.id}
              aria-current={selectedId === agent.id ? 'true' : undefined}
              className="hover:bg-muted/40 aria-[current=true]:bg-muted/60"
            >
              <td className="py-2 pr-3">
                <button
                  type="button"
                  aria-pressed={selectedId === agent.id}
                  className={SELECT_ROW_CLASS}
                  onClick={() => onSelect(agent.id)}
                >
                  {agentLabel(agent)}
                </button>
                <span className="block text-xs text-muted-foreground">
                  {agent.agent_kind ?? 'agent'} · {agent.id}
                </span>
                {phone && <Folder cwd={agent.cwd} />}
              </td>
              <td className="py-2 pr-3">
                <StatusPill status={uiStatus(agent)} />
                {blockedLabel(agent.agent_state) && (
                  <span className="block text-xs text-status-waiting">
                    {blockedLabel(agent.agent_state)}
                  </span>
                )}
              </td>
              {!phone && (
                <td className="max-w-[20rem] truncate py-2 font-mono text-xs text-muted-foreground">
                  {agent.cwd ?? '—'}
                </td>
              )}
            </tr>
          ))}
          {unmanaged.map((session) => (
            <tr key={session.sessionId} className="hover:bg-muted/40">
              <td className="py-2 pr-3">
                <button
                  type="button"
                  aria-pressed={selectedId === `claude:${session.sessionId}`}
                  className={SELECT_ROW_CLASS}
                  onClick={() => onSelect(`claude:${session.sessionId}`)}
                >
                  {claudeLabel(session)}
                </button>
                <span className="block text-xs text-muted-foreground">
                  {session.agent ?? 'agent'} · {session.sessionId.slice(0, 8)} ·{' '}
                  <span className="text-status-waiting">unmanaged</span>
                </span>
                {phone && <Folder cwd={session.cwd} />}
              </td>
              <td className="py-2 pr-3">
                <StatusPill status={claudeUiStatus(session)} />
              </td>
              {!phone && (
                <td className="max-w-[20rem] truncate py-2 font-mono text-xs text-muted-foreground">
                  {session.cwd || '—'}
                </td>
              )}
            </tr>
          ))}
          {agents.length === 0 && unmanaged.length === 0 && (
            <tr>
              <td colSpan={3} className="py-8 text-center text-sm text-muted-foreground">
                No agent is running.
              </td>
            </tr>
          )}
        </tbody>
      </table>
    </div>
  )
}

/** The working folder under the name, where a phone has no Directory column. */
function Folder({ cwd }: { cwd?: string | null }) {
  if (!cwd) return null
  return <span className="block font-mono text-xs break-all text-muted-foreground">{cwd}</span>
}
