import { Button, Input, RefreshButton, SkeletonLine } from "@cloudflare/kumo"
import { MagnifyingGlass } from "@phosphor-icons/react"
import { useHistoryLength } from "./UptimeBar"
import { Brand } from "./Brand"
import { Line, UptimeLoading } from "./Loading"
import { ThemePicker } from "./ThemePicker"
import { statusLabel, type MonitorStatus } from "../monitors"

const states = ["up", "down", "maintenance", "paused", "unknown"] as const

export function StatusFilters({ selected = [], counts, change }: {
  selected?: MonitorStatus[]
  counts?: Record<MonitorStatus, number>
  change?: (statuses: MonitorStatus[]) => void
}) {
  return (
    <div className="status-filters" role="group" aria-label="按状态筛选">
      {states.map((status) => {
        const checked = selected.includes(status)
        return (
          <Button
            key={status}
            variant="ghost"
            data-status={status}
            disabled={!change}
            aria-pressed={checked}
            onClick={() => change?.(checked ? selected.filter((v) => v !== status) : [...selected, status])}
          >
            {statusLabel[status]}
            <strong>{counts ? counts[status] : <SkeletonLine className="w-7 h-4" />}</strong>
          </Button>
        )
      })}
    </div>
  )
}

export function StatusSearch({ value = "", change }: { value?: string; change?: (value: string) => void }) {
  return (
    <div className="status-search">
      <MagnifyingGlass size={17} aria-hidden />
      <Input
        size="lg"
        type="search"
        placeholder="搜索服务或分组"
        aria-label="搜索服务或分组"
        value={value}
        disabled={!change}
        onChange={(e) => change?.(e.target.value)}
      />
    </div>
  )
}

export function StatusRange() {
  const length = useHistoryLength()
  return (
    <div className="status-range">
      <span>{length - 1} 天前</span>
      <span>今天</span>
    </div>
  )
}

export function StatusLegend() {
  return (
    <footer>
      <span>每日检测 · UTC</span>
      <span data-condition="up">全部成功</span>
      <span data-condition="mixed">部分失败</span>
      <span data-condition="down">全部失败</span>
      <span data-condition="empty">无记录</span>
    </footer>
  )
}

export function ServicesLoading() {
  return (
    <div role="status" aria-label="正在加载服务状态" aria-busy="true">
      <div className="inline-item muted">
        <Line width={110} /> · 共 <Line width={22} /> 项服务
      </div>
      <StatusFilters />
      <div className="status-tools"><StatusSearch /></div>
      <div className="status-section">
        <div className="status-toggle">
          <SkeletonLine className="size-4 shrink-0 rounded-md" /><Line width={106} height={24} />
          <div className="inline-item status-count muted"><Line width={20} />项服务</div>
        </div>
        <div className="status-services">
          {[120, 76, 108, 92, 68].map((width) => (
            <article key={width}>
              <div className="status-service">
                <SkeletonLine className="size-4 shrink-0 rounded-full" />
                <Line width={width} height={22.5} />
                <div className="status-rate inline-item">24 小时 <Line width={46} /></div>
                <Line width={28} />
              </div>
              <UptimeLoading />
            </article>
          ))}
          <StatusRange />
        </div>
      </div>
      <StatusLegend />
    </div>
  )
}

export function StatusUpdated({ at }: { at?: number }) {
  if (at === undefined) return <div className="inline-item status-updated">更新于 <Line width={52} /></div>
  const date = new Date(at * 1000)
  return <time dateTime={date.toISOString()}>更新于 {date.toLocaleTimeString("zh-CN", { hour12: false })}</time>
}

export function PublicStatusLoading() {
  return (
    <div className="public-status">
      <header>
        <div>
          <Brand />
          <StatusUpdated />
          <ThemePicker disabled />
          <RefreshButton aria-label="刷新服务状态" disabled />
        </div>
      </header>
      <main><h1>服务状态</h1><ServicesLoading /></main>
    </div>
  )
}
