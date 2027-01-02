import { act } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, expect, test, vi } from "vitest"
import { useRemote } from "../src/api"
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
