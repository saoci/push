import { lazy, Suspense, useState } from "react"
import { Button, Input, Loader, Popover, Select } from "@cloudflare/kumo"
import { CalendarBlank } from "@phosphor-icons/react"
import type { Channel } from "../api"
import { ChannelName } from "./Common"

const FilterCalendar = lazy(() => import("./FilterCalendar"))

export const emptyFilters = { channel: "all", start: "", end: "", uuid: "", recipient: "", error: "" }
export type Filters = typeof emptyFilters

function midnight(date: string, nextDay = false) {
  const value = new Date(date + "T00:00:00")
  if (nextDay) value.setDate(value.getDate() + 1)
  return Math.floor(value.getTime() / 1000)
}

export function appendFilters(params: URLSearchParams, filters: Filters) {
  if (filters.channel !== "all") params.set("channel_id", filters.channel)
  if (filters.start) params.set("from", String(midnight(filters.start)))
  if (filters.end) params.set("until", String(midnight(filters.end, true)))
  if (filters.uuid) params.set("batch", filters.uuid)
  if (filters.recipient) params.set("recipient", filters.recipient)
  if (filters.error) params.set("error", filters.error)
}

interface Props {
  filters: Filters
  channels: Channel[]
  apply: (values: Filters) => void
  reset: () => void
}

export function HistoryFilters({ filters, channels, apply, reset }: Props) {
  const [range, setRange] = useState({ start: filters.start, end: filters.end })
  const [open, setOpen] = useState(false)
  const { start, end } = range
  const period = start && end ? start + " 至 " + end : start ? start + " 起" : end ? "截至 " + end : "不限日期"
  return (
    <form
      className="advanced-filters"
      onSubmit={(e) => {
        e.preventDefault()
        const fields = new FormData(e.currentTarget)
        const field = (key: string) => String(fields.get(key) ?? "").trim()
        apply({
          channel: field("channel") || "all",
          start,
          end,
          uuid: field("uuid"),
          recipient: field("recipient"),
          error: field("error"),
        })
      }}
    >
      <Select<string>
        label="通道或群组"
        name="channel"
        defaultValue={filters.channel}
        items={[
          { value: "all", label: "全部通道" },
          ...channels.map((c) => ({ value: String(c.id), label: <ChannelName name={c.name} kind={c.kind} /> })),
        ]}
      />
      <div className="date-filter">
        <span>发送日期</span>
        <Popover.Root open={open} onOpenChange={setOpen}>
          <Popover.Trigger
            render={<Button icon={CalendarBlank} aria-label={"发送日期，" + period} />}
          >
            {period}
          </Popover.Trigger>
          <Popover.Content align="start" className="date-popup" aria-label="选择发送日期">
            <Suspense fallback={<Loader aria-label="正在加载日历" />}>
              <FilterCalendar range={range} change={setRange} close={() => setOpen(false)} />
            </Suspense>
          </Popover.Content>
        </Popover.Root>
      </div>
      <Input label="批次 UUID" name="uuid" defaultValue={filters.uuid} maxLength={64} placeholder="完整 UUID" />
      <Input label="接收人" name="recipient" defaultValue={filters.recipient} placeholder="接收人包含" />
      <Input label="失败原因" name="error" defaultValue={filters.error} placeholder="错误说明或错误码" />
      <div className="inline-item wrap-items">
        <Button type="submit" variant="primary">应用筛选</Button>
        <Button type="button" onClick={reset}>重置全部</Button>
      </div>
    </form>
  )
}
