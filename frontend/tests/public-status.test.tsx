import { act } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, expect, test, vi } from "vitest"
import { SiteContext } from "../src/components/Brand"
import { UptimeBar } from "../src/components/UptimeBar"
import PublicStatus from "../src/pages/PublicStatus"

Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })
let root: Root
let container: HTMLElement
const today = Date.UTC(2027, 0, 1) / 1000

beforeEach(() => {
  history.replaceState(null, "", "/status")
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

async function searchFor(value: string) {
  const search = container.querySelector<HTMLInputElement>('input[type="search"]')!
  await act(() => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(search, value)
    search.dispatchEvent(new Event("input", { bubbles: true }))
  })
}

test("公开页仅请求公开数据，支持多状态筛选与模糊搜索", async () => {
  const items = [
    { name: "API 入口", status: "up", kind: "http", day: [99, 100], days: [] },
    { name: "备份", status: "down", kind: "heartbeat", day: [1, 2], days: [] },
    { name: "归档", status: "unknown", kind: "tcp", day: [0, 0], days: [] },
    { name: "报表", status: "maintenance", kind: "heartbeat", day: [1, 1], days: [] },
  ]
  const fetch = vi.fn(async () => Response.json({ at: today, items }))
  vi.stubGlobal("fetch", fetch)
  await act(() => root.render(
    <SiteContext.Provider value={{ site: { name: "测试站", logo: "" }, error: "", saved: () => {} }}>
      <PublicStatus />
    </SiteContext.Provider>,
  ))
  expect(fetch).toHaveBeenCalledTimes(1)
  expect(fetch).toHaveBeenCalledWith("/api/status", expect.objectContaining({ method: "GET" }))
  const services = () => [...container.querySelectorAll("h3")].map((e) => e.textContent)
  expect(services()).toEqual(["API 入口", "归档", "备份", "报表"])
  const filter = (state: string) => container.querySelector<HTMLButtonElement>(`button[data-status="${state}"]`)!
  await act(() => filter("maintenance").click())
  expect(services()).toEqual(["报表"])
  expect(filter("maintenance").textContent).toContain("维护中")
  await act(() => filter("maintenance").click())
  await act(() => filter("down").click())
  expect(services()).toEqual(["备份"])
  await act(() => filter("up").click())
  expect(services()).toEqual(["API 入口", "备份"])
  await searchFor("api")
  expect(services()).toEqual(["API 入口"])
  expect(filter("down").textContent).toContain("1")
  expect(container.textContent).toContain("1 项服务发生故障 · 共 4 项服务")
  expect(container.textContent).toContain("99.00%")
  await act(() => container.querySelector<HTMLButtonElement>(".status-selection button")!.click())
  expect(services()).toHaveLength(4)
})

test("搜索和状态筛选展开匹配分组，刷新保留手动收起，清空恢复筛选前状态", async () => {
  const item = { status: "up", kind: "http", day: [1, 1], days: [] }
  const items = [{ ...item, name: "API", group: "网站" }, { ...item, name: "网关" }]
  const fetch = vi.fn()
    .mockResolvedValueOnce(Response.json({ at: today, items }))
    .mockResolvedValueOnce(Response.json({ at: today + 30, items: [...items, { ...item, name: "备份", status: "down" }] }))
  vi.stubGlobal("fetch", fetch)
  await act(() => root.render(<PublicStatus />))
  const toggles = () => [...container.querySelectorAll<HTMLButtonElement>(".status-toggle")]
  const expanded = () => toggles().map((button) => button.getAttribute("aria-expanded"))
  const bulk = () => container.querySelector<HTMLButtonElement>(".status-tools > button")
  expect(bulk()?.textContent).toBe("全部收起")
  await act(() => bulk()!.click())
  expect(expanded()).toEqual(["false", "false"])
  expect(bulk()?.textContent).toBe("全部展开")
  await act(() => bulk()!.click())
  expect(expanded()).toEqual(["true", "true"])
  await act(() => toggles()[0].click())
  await searchFor("网站")
  expect(expanded()).toEqual(["true"])
  expect(bulk()).toBeNull()
  await act(() => toggles()[0].click())
  await act(() => container.querySelector<HTMLButtonElement>('button[aria-label="刷新服务状态"]')!.click())
  expect(fetch).toHaveBeenCalledTimes(2)
  expect(container.textContent).toContain("1 项服务发生故障 · 共 3 项服务")
  expect(expanded()).toEqual(["false"])
  await searchFor("api")
  expect(expanded()).toEqual(["true"])
  await searchFor("")
  expect(expanded()).toEqual(["false", "true"])
  await act(() => container.querySelector<HTMLButtonElement>('button[data-status="up"]')!.click())
  expect(expanded()).toEqual(["true", "true"])
  await act(() => bulk()!.click())
  expect(expanded()).toEqual(["false", "false"])
  await act(() => container.querySelector<HTMLButtonElement>('button[data-status="down"]')!.click())
  expect(expanded()).toEqual(["true", "true"])
  await act(() => container.querySelector<HTMLButtonElement>(".status-selection button")!.click())
  expect(expanded()).toEqual(["false", "true"])
})

test("按 UTC 日期排列历史，方向键可查看缺测和部分失败", async () => {
  await act(() => root.render(
    <UptimeBar at={today + 86399} name="网站" days={[[today - 172800, 0, 1], [today, 8, 10]]} />,
  ))
  const bar = container.querySelector<HTMLElement>('[role="slider"]')!
  expect(bar.querySelectorAll(".uptime-day")).toHaveLength(90)
  const move = (key: string) => act(() => {
    bar.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true }))
  })
  await act(() => bar.focus())
  expect(bar.textContent).toContain("80.00%")
  expect(bar.textContent).toContain("2027年1月1日")
  await move("ArrowLeft")
  expect(bar.textContent).toContain("无检测记录")
  await move("ArrowLeft")
  expect(bar.textContent).toContain("成功 0 / 1 次")
  await move("Escape")
  expect(bar.textContent).toBe("")
})

test("子页独立请求、跨协议分组并在下线后移除页面品牌和历史内容", async () => {
  history.replaceState(null, "", "/status/team-web/")
  const logo = "data:image/png;base64,AAAA"
  const icon = document.createElement("link")
  icon.rel = "icon"
  document.head.append(icon)
  const item = { status: "up", kind: "http", day: [1, 1], days: [] }
  const page = {
    at: today,
    logo,
    title: "团队服务",
    items: [
      { ...item, name: "博客", group: "网站" },
      { ...item, name: "网关", group: "开发者" },
      { ...item, name: "检查端口", kind: "tcp", group: "网站" },
      { ...item, name: "计划任务", kind: "heartbeat" },
    ],
    announcements: [{ title: "例行维护", content: "周六凌晨", start: null, end: null }],
  }
  const fetch = vi.fn()
    .mockResolvedValueOnce(Response.json(page))
    .mockResolvedValueOnce(Response.json({ message: "页面不存在" }, { status: 404 }))
  vi.stubGlobal("fetch", fetch)
  try {
    await act(() => root.render(
      <SiteContext.Provider value={{ site: { name: "站点", logo: "/site.png" }, error: "", saved: () => {} }}>
        <PublicStatus />
      </SiteContext.Provider>,
    ))
    expect(fetch).toHaveBeenCalledTimes(1)
    expect(fetch).toHaveBeenCalledWith("/api/status/team-web", expect.objectContaining({ method: "GET" }))
    expect(document.title).toBe("站点 · 团队服务")
    expect(icon.href).toBe(logo)
    expect(container.querySelector("img")!.getAttribute("src")).toBe(logo)
    const names = (selector: string) => [...container.querySelectorAll(selector)].map((el) => el.textContent)
    expect(names(".status-section h2")).toEqual(["网站2 项服务", "开发者1 项服务", "心跳监控1 项服务"])
    expect(names("h3")).toEqual(["博客", "检查端口", "网关", "计划任务"])
    const toggle = container.querySelector<HTMLButtonElement>(".status-section h2 button")!
    expect(toggle.getAttribute("aria-expanded")).toBe("true")
    await act(() => toggle.click())
    expect(toggle.getAttribute("aria-expanded")).toBe("false")
    await act(() => toggle.click())
    expect(toggle.getAttribute("aria-expanded")).toBe("true")
    await searchFor("网站")
    expect(names("h3")).toEqual(["博客", "检查端口"])
    await act(() => container.querySelector<HTMLButtonElement>('button[aria-label="刷新服务状态"]')!.click())
    expect(container.textContent).toContain("页面不存在")
    expect(container.textContent).not.toMatch(/团队服务|例行维护|博客|检查端口/)
    expect(document.title).toBe("站点 · 服务状态")
    expect(icon.getAttribute("href")).toBe("/site.png")
    expect(container.querySelector("img")!.getAttribute("src")).toBe("/site.png")
  } finally {
    icon.remove()
  }
})

test("没有服务时仍能展示纯文本公告，按服务器时间开始并到期隐藏", async () => {
  vi.useFakeTimers()
  history.replaceState(null, "", "/status/")
  const announcements = [
    { title: "公告 A", content: "<img src=x>\n第二行", start: today, end: today + 2 },
    { title: "公告 B", content: "持续展示", start: null, end: null },
    { title: "公告 C", content: "已结束", start: null, end: today },
  ]
  const fetch = vi.fn(async () => Response.json({ at: today, items: [], announcements }))
  vi.stubGlobal("fetch", fetch)
  await act(() => root.render(<PublicStatus />))
  expect(fetch).toHaveBeenCalledWith("/api/status", expect.objectContaining({ method: "GET" }))
  expect(document.title).toBe("Gateway · 服务状态")
  expect(container.querySelector("header img")!.getAttribute("src")).toBe("/gateway.svg")
  expect(container.textContent).toContain("暂无公开服务")
  expect(container.querySelector("aside img")).toBeNull()
  expect(container.textContent).toContain("<img src=x>\n第二行")
  expect(container.textContent).not.toContain("公告 C")
  await act(() => { vi.advanceTimersByTime(2000) })
  expect(container.textContent).not.toContain("公告 A")
  expect(container.textContent).toContain("公告 B")
  expect(fetch).toHaveBeenCalledTimes(1)
})

test("非法短名称不会请求默认页或将地址拼接到其他接口", async () => {
  const fetch = vi.fn()
  vi.stubGlobal("fetch", fetch)
  for (const suffix of ["A", "-draft", "draft-", "a/b", "%2F", "x".repeat(49), "/"]) {
    history.replaceState(null, "", "/status/" + suffix)
    await act(() => root.render(<PublicStatus />))
    expect(container.textContent).toContain("状态页地址无效")
  }
  expect(fetch).not.toHaveBeenCalled()
})
