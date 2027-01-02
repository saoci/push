import { cloneElement, memo, useMemo, useState, useSyncExternalStore, type PointerEvent } from "react"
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
const dayListeners = new Set<() => void>()
let midnight: number

function utcDay(at = Date.now() / 1000) {
  return Math.floor(at / secondsPerDay) * secondsPerDay
}

// All live calendars share a single timer, even when no checks arrive overnight.
function scheduleMidnight() {
  midnight = window.setTimeout(() => {
    scheduleMidnight()
    dayListeners.forEach((update) => update())
  }, (utcDay() + secondsPerDay) * 1000 - Date.now())
}

function subscribeDay(update: () => void) {
  if (!dayListeners.size) scheduleMidnight()
  dayListeners.add(update)
  return () => {
    dayListeners.delete(update)
    if (!dayListeners.size) window.clearTimeout(midnight)
  }
}

const fixedDay = () => () => {}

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

export function UptimeBar({ days, name, at }: Props) {
  const today = useSyncExternalStore(at === undefined ? subscribeDay : fixedDay, () => utcDay(at))
  return <Calendar days={days} name={name} today={today} />
}

const Calendar = memo(function Calendar({ days, name, today }: { days: Day[]; name: string; today: number }) {
  const length = useHistoryLength()
  const start = today - (length - 1) * secondsPerDay
  const samples = useMemo(() => new Map(days.map((day) => [day[0], day])), [days])
  const cells = useMemo(() => Array.from({ length }, (_, i) => (
    <span
      key={i}
      className="uptime-day"
      data-index={i}
      data-condition={dayStatus(samples.get(start + i * secondsPerDay))}
    />
  )), [length, samples, start])
  const [index, select] = useState<number>()
  const active = Math.min(index ?? length - 1, length - 1)
  const selected = start + active * secondsPerDay
  const [, success, total] = samples.get(selected) ?? [selected, 0, 0]
  const label = date.format(selected * 1000) + " UTC"
  const result = total ? `成功 ${success} / ${total} 次 · ${uptime([success, total])}` : "无检测记录"
  const bars = cells.slice()
  if (index !== undefined) bars[active] = cloneElement(cells[active], { "data-selected": true })

  function inspect(event: PointerEvent<HTMLDivElement>) {
    // Hover usually hits a cell directly. Gaps and captured touch drags need coordinates.
    const cell = (event.target as HTMLElement).dataset.index
    let pos = Number(cell)
    if (cell === undefined || (event.type === "pointermove" && event.buttons)) {
      const { left, width } = event.currentTarget.getBoundingClientRect()
      if (!width) return
      pos = Math.max(0, Math.min(length - 1, Math.floor(((event.clientX - left) / width) * length)))
    }
    if (pos !== index || event.type === "pointerdown") select(pos)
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
      {bars}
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
}, (prev, next) => prev.name === next.name && prev.today === next.today && (
  prev.days === next.days || (prev.days.length === next.days.length && prev.days.every(([at, ok, total], i) => {
    const day = next.days[i]
    return at === day[0] && ok === day[1] && total === day[2]
  }))
))
