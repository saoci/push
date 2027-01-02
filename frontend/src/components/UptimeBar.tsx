import { useState, useSyncExternalStore, type PointerEvent } from "react"
import { uptime, type Day } from "../monitors"
import "../public-status.css"

const mobile = window.matchMedia?.("(max-width: 540px)")
function subscribe(update: () => void) {
  mobile?.addEventListener("change", update)
  return () => mobile?.removeEventListener("change", update)
}
export function useHistoryLength() {
  return useSyncExternalStore(subscribe, () => mobile?.matches ? 30 : 90)
}

const secondsPerDay = 86400
const date = new Intl.DateTimeFormat("zh-CN", { dateStyle: "long", timeZone: "UTC" })

function dayStatus(sample?: Day) {
  if (!sample?.[2]) return "empty"
  if (sample[1] === sample[2]) return "up"
  return sample[1] ? "mixed" : "down"
}

interface Props {
  days: Day[]
  name: string
  at?: number
}

// Align the calendar with the server's UTC day buckets. A missing bucket
// stays empty even if checks immediately before and after it succeeded.
export function UptimeBar({ days, name, at = Date.now() / 1000 }: Props) {
  const length = useHistoryLength()
  const today = Math.floor(at / secondsPerDay) * secondsPerDay
  const samples = new Map(days.map((day) => [day[0], day]))
  const [index, select] = useState<number>()
  const active = Math.min(index ?? length - 1, length - 1)
  const start = today - (length - 1) * secondsPerDay
  const selected = start + active * secondsPerDay
  const [, success, total] = samples.get(selected) ?? [selected, 0, 0]
  const label = date.format(selected * 1000) + " UTC"
  const result = total ? `成功 ${success} / ${total} 次 · ${uptime([success, total])}` : "无检测记录"

  function inspect(event: PointerEvent<HTMLDivElement>) {
    const { left, width } = event.currentTarget.getBoundingClientRect()
    const pos = Math.floor(((event.clientX - left) / width) * length)
    select(Math.max(0, Math.min(length - 1, pos)))
  }

  return (
    <div
      className="uptime-bar"
      role="slider"
      tabIndex={0}
      aria-label={`${name} 最近 ${length} 天的检测记录`}
      aria-valuemin={1}
      aria-valuemax={length}
      aria-valuenow={active + 1}
      aria-valuetext={label + "，" + result}
      onFocus={() => select(length - 1)}
      onBlur={() => select(undefined)}
      onKeyDown={(event) => {
        if (event.key === "ArrowLeft" || event.key === "ArrowDown") select(Math.max(0, active - 1))
        else if (event.key === "ArrowRight" || event.key === "ArrowUp") select(Math.min(length - 1, active + 1))
        else if (event.key === "Home") select(0)
        else if (event.key === "End") select(length - 1)
        else if (event.key === "Escape") select(undefined)
        else return
        event.preventDefault()
      }}
      onPointerDown={(event) => {
        event.currentTarget.focus({ preventScroll: true })
        inspect(event)
      }}
      onPointerMove={inspect}
      onPointerLeave={(event) => {
        if (event.pointerType !== "touch") select(undefined)
      }}
    >
      {Array.from({ length }, (_, i) => (
        <span
          key={i}
          className="uptime-day"
          data-condition={dayStatus(samples.get(start + i * secondsPerDay))}
          data-selected={(index !== undefined && i === active) || undefined}
        />
      ))}
      {index !== undefined && (
        <span
          aria-hidden
          className="uptime-tip"
          style={{ left: `clamp(0px, ${(active + 0.5) * 100 / length}% - 106px, 100% - 212px)` }}
        >
          <strong>{result}</strong>
          <span>{label}</span>
        </span>
      )}
    </div>
  )
}
