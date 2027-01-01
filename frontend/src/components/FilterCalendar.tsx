import { Button, DatePicker, Input } from "@cloudflare/kumo"
import { zhCN } from "date-fns/locale/zh-CN"
import type { Filters } from "./HistoryFilters"

const fullDate = new Intl.DateTimeFormat("zh-CN", { dateStyle: "full" })
type Period = Pick<Filters, "start" | "end">

function dateString(day?: Date) {
  if (!day) return ""
  const pad = (value: number) => String(value).padStart(2, "0")
  return [day.getFullYear(), pad(day.getMonth() + 1), pad(day.getDate())].join("-")
}

interface Props {
  range: Period
  change: (period: Period) => void
  close: () => void
}

export default function FilterCalendar({ range, change, close }: Props) {
  const from = range.start ? new Date(range.start + "T00:00:00") : undefined
  const to = range.end ? new Date(range.end + "T00:00:00") : undefined
  return (
    <>
      <div className="date-bounds">
        <Input
          label="开始日期"
          type="date"
          value={range.start}
          onChange={(event) => change({ ...range, start: event.target.value })}
        />
        <Input
          label="结束日期"
          type="date"
          value={range.end}
          onChange={(event) => change({ ...range, end: event.target.value })}
        />
      </div>
      <DatePicker
        mode="range"
        locale={zhCN}
        defaultMonth={from ?? to}
        selected={from ? { from, to } : undefined}
        resetOnSelect
        onChange={(dates) => change({ start: dateString(dates?.from), end: dateString(dates?.to) })}
        labels={{
          labelPrevious: () => "上个月",
          labelNext: () => "下个月",
          labelNav: () => "切换月份",
          labelDayButton: (day, state) =>
            (state.today ? "今天，" : "") + fullDate.format(day) + (state.selected ? "，已选" : ""),
        }}
      />
      <div className="inline-item between">
        <Button variant="ghost" onClick={() => change({ start: "", end: "" })}>清除日期</Button>
        <Button variant="primary" onClick={close}>完成</Button>
      </div>
    </>
  )
}
