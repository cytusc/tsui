// 选点策略文案：口径来自 src/host/strategy.rs 与 TUI 的策略说明。
// 标签用 Clash / Mihomo 里最常见的叫法：手动选择 / 自动选择 / 故障转移。
export const STRATEGY_LABEL: Record<string, string> = {
  manual: '手动选择',
  auto: '自动选择',
  failover: '故障转移',
}

export const STRATEGY_SHORT: Record<string, string> = {
  manual: '固定出口，不自动切换',
  auto: '自动切到更快的节点',
  failover: '失效切走，恢复切回',
}

export const STRATEGY_DESC: Record<string, string> = {
  manual: '固定当前出口，不自动切换；点出口节点手动换',
  auto: '后台测速选最快；连续两次都比当前节点快 30ms 且快 20% 以上才切换；当前节点失败两次后切到最快可用节点',
  failover: '以设置时的节点为首选；不可用时切到最快可用节点，恢复后自动切回首选',
}

export const STRATEGYS = ['manual', 'auto', 'failover'] as const
export type Strategy = (typeof STRATEGYS)[number]