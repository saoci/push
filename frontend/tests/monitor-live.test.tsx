import { act } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, expect, test, vi } from "vitest"
import { useRemote } from "../src/api"
import MonitorSummary from "../src/components/MonitorSummary"
import Monitors from "../src/pages/Monitors"

Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })
let root: Root
let container: HTMLElement

beforeEach(() => {
  container = document.createElement("section")
  document.body.append(container)
  root = createRoot(container)
})
afterEach(async () => {
  await act(() => root.unmount())
  container.remove()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

function Reader({ path, revision, feed }: { path: string; revision: number; feed: number }) {
  const { data, loading, error } = useRemote<{ name: string }>(path, revision, feed)
  return <div>{loading ? "加载中" : error || data?.name}</div>
}

function delayedReads() {
  const replies: ((response: Response) => void)[] = []
  vi.stubGlobal("fetch", () => new Promise<Response>((resolve) => replies.push(resolve)))
  return replies
}

test("持续收到监控事件时依次展示完成的读取，每轮至多追加一次请求", async () => {
  const replies = delayedReads()
  const render = (feed: number) => act(() => root.render(<Reader path="monitors/1" revision={1} feed={feed} />))
  await render(0)
  for (let i = 1; i <= 4; i++) {
    for (let j = 1; j <= 3; j++) await render(i * 3 + j)
    expect(replies).toHaveLength(i)
    await act(async () => replies[i - 1](Response.json({ name: "结果" + i })))
    expect(container.textContent).toBe("结果" + i)
    expect(replies).toHaveLength(i + 1)
  }
  await act(async () => replies[4](Response.json({ name: "最终结果" })))
  expect(container.textContent).toBe("最终结果")
  expect(replies).toHaveLength(5)
})

test("实时读取长时间无响应后，取消挂起请求并处理等待中的刷新", async () => {
  vi.useFakeTimers()
  let first: AbortSignal | undefined
  const fetch = vi.fn(async (_path: string, options: RequestInit) => {
    if (first) return Response.json({ name: "已恢复" })
    first = options.signal!
    return new Promise<Response>((_, reject) => {
      first!.addEventListener("abort", () => reject(new Error("aborted")))
    })
  })
  vi.stubGlobal("fetch", fetch)
  await act(() => root.render(<Reader path="monitors/1" revision={0} feed={0} />))
  await act(() => root.render(<Reader path="monitors/1" revision={0} feed={1} />))
  expect(fetch).toHaveBeenCalledOnce()
  await act(async () => { await vi.advanceTimersByTimeAsync(30000) })
  expect(first?.aborted).toBe(true)
  expect(fetch).toHaveBeenCalledTimes(2)
  expect(container.textContent).toBe("已恢复")
})

test("切换监控和主动刷新立刻开始新请求，旧响应和待刷新事件均失效", async () => {
  const replies = delayedReads()
  const render = (path: string, revision: number, feed: number) => act(() =>
    root.render(<Reader path={path} revision={revision} feed={feed} />),
  )
  await render("monitors/1", 1, 0)
  await render("monitors/1", 1, 1)
  await render("monitors/2", 1, 1)
  await render("monitors/2", 1, 2)
  await render("monitors/2", 2, 2)
  expect(replies).toHaveLength(3)
  await act(async () => replies[2](Response.json({ name: "新配置" })))
  await act(async () => replies[1](Response.json({ name: "旧配置" })))
  await act(async () => replies[0](Response.json({ message: "其他监控" }, { status: 404 })))
  expect(container.textContent).toBe("新配置")
  expect(replies).toHaveLength(3)
})

test("监控趋势缺测时显示空状态，独立的查看全部链接保留当前状态计数", async () => {
  const dates = [0, 86400].map((s) => new Date(s * 1000))
  vi.stubGlobal("fetch", async (path: string) => path === "/api/monitors/summary?edges=0,86400"
    ? Response.json({ up: 2, down: 1, paused: 0, unknown: 0, maintenance: 0, days: [[0, 0]] })
    : new Response(null, { status: 503 }))
  await act(() => root.render(<MonitorSummary revision={0} dates={dates} edges="0,86400" />))
  expect(container.querySelector(".panel-head h2")?.textContent).toBe("监控趋势")
  expect(container.querySelector('a[href="#monitors"]')?.textContent).toBe("查看全部")
  expect(container.querySelector(".metrics")?.textContent).toContain("可用率—")
  expect(container.textContent).toContain("近 1 天暂无检测记录")
  const counts = container.querySelector(".monitor-summary")?.textContent
  expect(counts).toContain("故障 1")
  expect(counts).toContain("正常 2")
  expect(counts).not.toContain("已暂停")
})

test.each(["http", "heartbeat"])("%s 详情加载时沿用列表名称，仅主动检测预留响应时间图", async (kind) => {
  const monitor = {
    id: 1, config: { name: "备份", kind, target: "", interval: 60, grace: 0, channel_id: null },
    state: { status: "up", since: 100, ms: null }, day: [1, 1], days: [],
  }
  vi.stubGlobal("scrollTo", vi.fn())
  vi.stubGlobal("fetch", async (path: string) => {
    if (path === "/api/monitors/stream") return new Response(null, { status: 503 })
    if (path === "/api/monitors") return Response.json([monitor])
    return new Promise<Response>(() => {})
  })
  await act(() => root.render(<Monitors channels={[]} revision={0} messageFeed={0} refresh={vi.fn()} />))
  await act(() => container.querySelector<HTMLButtonElement>('[aria-label="备份"]')!.click())
  const pending = container.querySelector('[aria-label="正在加载监控详情"]')!
  const actions = container.querySelector(".monitor-detail-actions")!
  expect(actions.querySelector(".skeleton-line")).toBeNull()
  expect(actions.querySelectorAll("button:disabled")).toHaveLength(kind === "heartbeat" ? 3 : 4)
  expect(actions.textContent).toContain("暂停监控")
  expect(actions.textContent).toContain("编辑")
  expect(pending.querySelector("h2")?.textContent).toBe("备份")
  expect(pending.querySelectorAll(".pending-chart")).toHaveLength(kind === "heartbeat" ? 0 : 1)
  expect(pending.querySelector(".monitor-facts")?.textContent).toContain(kind === "heartbeat" ? "最近上报" : "检测耗时")
  expect(Array.from(pending.querySelectorAll(".monitor-metrics dt"), (dt) => dt.textContent))
    .toEqual(["24 小时可用率", "7 天可用率", "30 天可用率"])
  expect(pending.querySelector(".monitor-axis")?.textContent).toContain("今天")
  expect(pending.querySelector(".pending-uptime")).not.toBeNull()
})

test("监控详情的独立标题栏显示当前状态并可展开最近检测", async () => {
  const monitor = {
    id: 1, config: { name: "首页", kind: "http", target: "https://example.test", interval: 60, channel_id: null },
    state: { status: "up", since: 100, ms: 42 }, day: [1, 1], days: [],
  }
  vi.stubGlobal("scrollTo", vi.fn())
  vi.stubGlobal("fetch", async (path: string) => {
    if (path === "/api/monitors/stream") return new Response(null, { status: 503 })
    if (path === "/api/monitors") return Response.json([monitor])
    return Response.json({
      ...monitor, week: [1, 1], month: [1, 1], incidents: [], alerts: [],
      checks: [{ at: 100, ok: true, ms: 42, reason: null }],
    })
  })
  await act(() => root.render(<Monitors channels={[]} revision={0} messageFeed={0} refresh={vi.fn()} />))
  await act(() => container.querySelector<HTMLButtonElement>('[aria-label="首页"]')!.click())
  expect(Array.from(container.querySelectorAll(".panel-head h2"), (h) => h.textContent))
    .toEqual(["首页", "响应时间", "故障事件", "告警投递", "最近 1 次检测"])
  expect(container.querySelector('.panel-head [data-monitor-status="up"]')?.textContent).toContain("正常")
  const toggle = container.querySelector<HTMLButtonElement>(".panel-head h2 button")!
  expect(toggle.getAttribute("aria-expanded")).toBe("false")
  await act(() => toggle.click())
  expect(toggle.getAttribute("aria-expanded")).toBe("true")
  const checks = container.querySelector(".monitor-log:not(:empty)")?.textContent
  expect(checks).toContain("成功")
  expect(checks).toContain("42 ms")
  await act(() => toggle.click())
  expect(toggle.getAttribute("aria-expanded")).toBe("false")
})

test("消息事件只刷新监控详情中的投递结果，不重新读取整个监控列表", async () => {
  const monitor = {
    id: 1, config: { name: "备份", kind: "heartbeat", public_name: "", interval: 3600, grace: 0, channel_id: null },
    state: { status: "up", since: 100, ms: null }, day: [1, 1], days: [],
  }
  let status = "queued"
  const fetch = vi.fn(async (path: string) => {
    if (path === "/api/monitors/stream") return new Response(null, { status: 503 })
    if (path === "/api/monitors") return Response.json([monitor])
    return Response.json({
      ...monitor, week: [1, 1], month: [1, 1], checks: [], incidents: [],
      alerts: [{ kind: "down", at: 100, status }],
    })
  })
  vi.stubGlobal("fetch", fetch)
  vi.stubGlobal("scrollTo", vi.fn())
  const render = (feed: number) => act(() => root.render(
    <Monitors channels={[]} revision={0} messageFeed={feed} refresh={vi.fn()} />,
  ))
  await render(0)
  await render(1)
  await act(() => container.querySelector<HTMLButtonElement>('[aria-label="备份"]')!.click())
  expect(container.textContent).toContain("投递中")
  status = "success"
  await render(2)
  expect(container.textContent).toContain("已送达")
  expect(fetch.mock.calls.filter(([path]) => path === "/api/monitors")).toHaveLength(1)
  expect(fetch.mock.calls.filter(([path]) => path === "/api/monitors/1")).toHaveLength(2)
})

test("监控只渲染当前页，跨页搜索和筛选不影响全部监控的统计", async () => {
  const monitors = Array.from({ length: 82 }, (_, i) => ({
    id: i + 1,
    config: { name: "服务" + (i + 1), kind: "heartbeat", public_name: "", interval: 60, target: "" },
    state: { status: i < 41 ? "up" : "down", since: 100, ms: null },
    day: i < 41 ? [3, 3] : [0, 1], days: [],
    status_pages: i === 81 ? [{ slug: "app", title: "应用", published: true, name: "Gateway" }] : [],
  }))
  vi.stubGlobal("fetch", async (path: string) => path === "/api/monitors"
    ? Response.json(monitors) : new Response(null, { status: 503 }))
  await act(() => root.render(<Monitors channels={[]} revision={0} messageFeed={0} refresh={vi.fn()} />))
  const stats = () => Array.from(container.querySelectorAll(".monitor-metrics dd"), (el) => el.textContent)
  expect(stats()).toEqual(["41", "41", "0", "75.00%"])
  expect(container.querySelectorAll('[role="slider"]')).toHaveLength(20)
  await act(() => container.querySelector<HTMLButtonElement>('[aria-label="下一页"]')!.click())
  expect(container.querySelector(".monitor-name")?.getAttribute("aria-label")).toBe("服务21")
  const down = Array.from(container.querySelectorAll("button")).find((b) => b.textContent === "故障")!
  await act(() => down.click())
  expect(container.querySelector(".monitor-name")?.getAttribute("aria-label")).toBe("服务42")
  await act(() => container.querySelector<HTMLButtonElement>('[aria-label="下一页"]')!.click())
  const search = container.querySelector<HTMLInputElement>('[aria-label="搜索监控"]')!
  await act(() => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(search, " gateway ")
    search.dispatchEvent(new Event("input", { bubbles: true }))
  })
  expect(container.querySelectorAll(".monitor-row")).toHaveLength(1)
  expect(container.querySelector(".monitor-name")?.getAttribute("aria-label")).toBe("服务82")
  expect(down.getAttribute("aria-pressed")).toBe("true")
  expect(stats()).toEqual(["41", "41", "0", "75.00%"])
})

test("从详情返回保留分页，实时刷新更新当前页并在末页消失时回退", async () => {
  const monitors = Array.from({ length: 21 }, (_, i) => ({
    id: i + 1, config: { name: "心跳" + (i + 1), kind: "heartbeat", public_name: "", interval: 60, target: "" },
    state: { status: "up", since: 100, ms: null }, day: [1, 1], days: [],
  }))
  vi.stubGlobal("scrollTo", vi.fn())
  vi.stubGlobal("fetch", async (path: string) => {
    if (path === "/api/monitors/stream") return new Response(null, { status: 503 })
    if (path === "/api/monitors") return Response.json(monitors)
    return Response.json({ ...monitors[20], week: [1, 1], month: [1, 1], checks: [], incidents: [], alerts: [] })
  })
  await act(() => root.render(<Monitors channels={[]} revision={0} messageFeed={0} refresh={vi.fn()} />))
  await act(() => container.querySelector<HTMLButtonElement>('[aria-label="下一页"]')!.click())
  const slider = container.querySelector<HTMLElement>('[role="slider"]')!
  const refresh = () => act(() => { document.dispatchEvent(new Event("visibilitychange")) })
  await act(() => {
    const cell = slider.querySelector<HTMLElement>(".uptime-day")!
    cell.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }))
    cell.click()
  })
  await refresh()
  expect(document.activeElement).toBe(slider)
  expect(slider.getAttribute("aria-valuenow")).toBe("1")
  expect(container.querySelector(".uptime-tip")).not.toBeNull()
  await act(() => container.querySelector<HTMLButtonElement>('[aria-label="心跳21"]')!.click())
  const back = Array.from(container.querySelectorAll("button")).find((b) => b.textContent === "返回列表")!
  await act(() => back.click())
  expect(container.querySelector(".monitor-name")?.getAttribute("aria-label")).toBe("心跳21")
  monitors[20].state.status = "down"
  await refresh()
  expect(container.querySelector(".monitor-result")?.textContent).toBe("故障")
  const last = monitors.pop()!
  await refresh()
  expect(container.querySelectorAll(".monitor-row")).toHaveLength(20)
  expect(container.querySelector('[aria-label="监控分页"]')).toBeNull()
  monitors.push(last)
  await refresh()
  expect(container.querySelector(".pagination")?.textContent).toContain("第 1 / 2 页")
})
