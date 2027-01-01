import { Button, Input, Select } from "@cloudflare/kumo"
import type { Channel } from "../api"
import { ChannelName } from "./Common"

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
  return (
    <form
      className="advanced-filters"
      onSubmit={(e) => {
        e.preventDefault()
        const fields = new FormData(e.currentTarget)
        const field = (key: string) => String(fields.get(key) ?? "").trim()
        apply({
          channel: field("channel") || "all",
          start: field("start"),
          end: field("end"),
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
      <Input label="开始日期" type="date" name="start" defaultValue={filters.start} />
      <Input label="结束日期" type="date" name="end" defaultValue={filters.end} />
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
