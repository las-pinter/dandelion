import type { Meta, StoryObj } from '@storybook/react-vite'
import { parseAgentDialog, type AgentDialog } from '@/lib/agent-dialog'
import { screens } from '@/lib/agent-dialog.fixtures'
import { DialogCard } from './DialogCard'

function dialogOf(text: string): AgentDialog {
  const dialog = parseAgentDialog(text)
  if (!dialog) throw new Error('fixture did not parse')
  return dialog
}

const meta: Meta<typeof DialogCard> = {
  title: 'Building blocks/DialogCard',
  component: DialogCard,
  args: { onAct: () => undefined, onUseKeys: () => undefined },
}
export default meta

type Story = StoryObj<typeof DialogCard>

export const Question: Story = { args: { dialog: dialogOf(screens.single) } }
export const MultiSelect: Story = { args: { dialog: dialogOf(screens.multi) } }
export const FreeText: Story = { args: { dialog: dialogOf(screens.typing) } }
export const Submit: Story = { args: { dialog: dialogOf(screens.submit) } }
export const Permission: Story = { args: { dialog: dialogOf(screens.permission) } }
export const Busy: Story = { args: { dialog: dialogOf(screens.single), busy: true } }
