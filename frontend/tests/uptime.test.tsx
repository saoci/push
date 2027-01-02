import { act } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, expect, test, vi } from "vitest"

Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })
const media = Object.assign(new EventTarget(), { matches: false })
vi.stubGlobal("matchMedia", () => media)
const { UptimeBar } = await import("../src/components/UptimeBar")
vi.unstubAllGlobals()

const today = Date.UTC(2026, 0, 1) / 1000
let root: Root
let container: HTMLElement

beforeEach(() => {
  container = document.createElement("div")
  document.body.append(container)
  root = createRoot(container)
})
afterEach(async () => {
  await act(() => root.unmount())
  container.remove()
  media.matches = false
  vi.useRealTimers()
})

test("按 UTC 对齐缺失和乱序的记录，键盘及窄屏切换保留可访问的日历", async () => {
  await act(() => root.render(
    <UptimeBar name="网站" at={today + 86399} days={[[today, 3, 4], [today - 172800, 0, 2]]} />,
  ))
  const bar = container.querySelector<HTMLElement>('[role="slider"]')!
  const key = (key: string) => act(() => { bar.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true })) })
  await act(() => bar.focus())
  expect(bar.getAttribute("aria-valuetext")).toContain("2026年1月1日 UTC，成功 3 / 4 次 · 75.00%")
  await key("ArrowLeft")
  expect(bar.getAttribute("aria-valuetext")).toContain("无检测记录")
  await key("ArrowDown")
  expect(bar.querySelector("[data-selected]")?.getAttribute("data-condition")).toBe("down")
  await key("Home")
  expect(bar.getAttribute("aria-valuenow")).toBe("1")
  await key("End")
  expect(bar.getAttribute("aria-valuenow")).toBe("90")
  await act(() => {
    media.matches = true
    media.dispatchEvent(new Event("change"))
  })
  expect(bar.getAttribute("aria-valuenow")).toBe("30")
  expect(bar.querySelectorAll(".uptime-day")).toHaveLength(30)
  await key("Escape")
  expect(bar.querySelector(".uptime-tip")).toBeNull()
})

test("悬停直接命中日期不读取布局，触摸拖动按坐标选择且不打开相邻日历", async () => {
  await act(() => root.render(<>
    <UptimeBar name="甲" days={[]} />
    <UptimeBar name="乙" days={[]} />
  </>))
  const [bar, other] = container.querySelectorAll<HTMLElement>('[role="slider"]')
  const bounds = vi.spyOn(bar, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 0, 900, 30))
  const cell = bar.children[5]
  const point = (type: string, init: PointerEventInit = {}) => act(() => {
    cell.dispatchEvent(new PointerEvent(type, { bubbles: true, ...init }))
  })
  await point("pointermove")
  await point("pointermove")
  expect(bounds).not.toHaveBeenCalled()
  expect(bar.getAttribute("aria-valuenow")).toBe("6")
  await point("pointerdown", { pointerType: "touch", buttons: 1 })
  expect(document.activeElement).toBe(bar)
  expect(bar.getAttribute("aria-valuenow")).toBe("6")
  await point("pointermove", { pointerType: "touch", buttons: 1, clientX: 705 })
  await point("pointerout", { pointerType: "touch" })
  expect(bar.getAttribute("aria-valuenow")).toBe("71")
  expect(other.querySelector("[data-selected]")).toBeNull()
  await point("pointerout", { pointerType: "mouse" })
  expect(bar.querySelector("[data-selected]")).toBeNull()
})

test("无刷新时实时日历跨 UTC 午夜更新，固定时间日历只响应传入日期和结果的变化", async () => {
  vi.useFakeTimers()
  vi.setSystemTime(today * 1000 - 1)
  const render = (at: number, success: number) => act(() => root.render(<>
    <UptimeBar name="实时" days={[[today - 86400, 1, 1]]} />
    <UptimeBar name="固定" at={at} days={[[today - 86400, success, 2]]} />
  </>))
  await render(today - 1, 1)
  const [live, fixed] = container.querySelectorAll('[role="slider"]')
  expect(live.lastElementChild?.getAttribute("data-condition")).toBe("up")
  await act(() => { vi.advanceTimersByTime(1) })
  expect(live.lastElementChild?.getAttribute("data-condition")).toBe("empty")
  expect(fixed.lastElementChild?.getAttribute("data-condition")).toBe("mixed")
  await render(today - 1, 2)
  expect(fixed.lastElementChild?.getAttribute("data-condition")).toBe("up")
  await render(today, 2)
  expect(fixed.lastElementChild?.getAttribute("data-condition")).toBe("empty")
})
