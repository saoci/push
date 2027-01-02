import { act } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, expect, test, vi } from "vitest"
import { StatusPageForm } from "../src/components/StatusPageForm"
import { StatusPageLinks, StatusPages } from "../src/components/StatusPages"
import type { Monitor } from "../src/monitors"
import type { StatusPage } from "../src/statusPages"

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
  vi.unstubAllGlobals()
})

const button = (text: string) => [...document.querySelectorAll("button")].find((b) => b.textContent === text)!
const input = (name: string) => document.querySelector<HTMLInputElement>('[name="' + name + '"]')!
const submit = () => act(() => document.querySelector<HTMLFormElement>("form#status-page")!.requestSubmit())

async function change(name: string, value: string) {
  const field = input(name)
  await act(() => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(field, value)
    field.dispatchEvent(new Event("input", { bubbles: true }))
  })
}

const page: StatusPage = {
  id: 4, revision: 3, slug: "api", published: false, title: "接口服务", logo: "",
  services: [{ monitor_id: 1, name: "查询", group: "交易" }, { monitor_id: 2, name: "认证", group: "" }],
  announcements: [],
}

test("新页面默认存草稿，可独立设置多条公告并校验展示时间", async () => {
  const fetch = vi.fn(async (_path: string, _options: RequestInit) => Response.json(page, { status: 201 }))
  vi.stubGlobal("fetch", fetch)
  const saved = vi.fn()
  await act(() => root.render(<StatusPageForm monitors={[]} saved={saved} close={vi.fn()} />))
  input("title").value = "接口服务"
  await change("slug", "-bad")
  await act(() => button("保存草稿").click())
  expect(document.body.textContent).toContain("首尾不能使用短横线")
  await change("slug", "api")
  await act(() => button("添加公告").click())
  await act(() => button("添加公告").click())
  input("announcement-title-0").value = "今晚更新"
  input("announcement-content-0").value = "影响 10 分钟"
  input("announcement-title-1").value = "维护"
  input("announcement-content-1").value = "<测试>"
  input("start-0").value = "2040-01-02T19:50"
  input("end-0").value = "2040-01-02T18:00"
  await submit()
  expect(document.body.textContent).toContain("结束展示时间应晚于开始展示时间")
  expect(fetch).not.toHaveBeenCalled()
  input("end-0").value = "2040-01-02T20:00"
  await submit()
  expect(saved).toHaveBeenCalledWith(page)
  expect(fetch).toHaveBeenCalledWith("/api/status-pages", expect.objectContaining({ method: "POST" }))
  const start = new Date(2040, 0, 2, 19, 50).getTime() / 1000
  expect(JSON.parse(String(fetch.mock.calls[0][1].body))).toEqual({
    title: "接口服务", slug: "api", published: false, logo: "", services: [],
    announcements: [
      { title: "今晚更新", content: "影响 10 分钟", start, end: start + 600 },
      { title: "维护", content: "<测试>", start: null, end: null },
    ],
  })
})

test("默认页固定公开，修改别名分组与排序时保留版本和公告秒数", async () => {
  const primary = {
    ...page, id: 1, slug: "", published: true,
    announcements: [{ title: "维护", content: "说明", start: 1828450228, end: null }],
  }
  const fetch = vi.fn(async (_path: string, _options: RequestInit) => Response.json(primary))
  vi.stubGlobal("fetch", fetch)
  await act(() => root.render(<StatusPageForm page={primary} monitors={[]} saved={vi.fn()} close={vi.fn()} />))
  expect(input("slug")).toBeNull()
  expect(document.querySelector('[role="switch"]')).toBeNull()
  await change("service-name-2", "  登录  ")
  await change("service-group-2", "访客")
  await act(() => document.querySelector<HTMLButtonElement>('button[aria-label^="上移 "][aria-label$="#2"]')!.click())
  await submit()
  expect(fetch).toHaveBeenCalledWith("/api/status-pages/1", expect.objectContaining({ method: "PUT" }))
  expect(JSON.parse(String(fetch.mock.calls[0][1].body))).toEqual({
    revision: 3, title: "接口服务", slug: "", published: true, logo: "", announcements: primary.announcements,
    services: [{ monitor_id: 2, name: "登录", group: "访客" }, page.services[0]],
  })
})

test("发布前重新检查版本，其他窗口改过的草稿不会被直接发布", async () => {
  const fetch = vi.fn(async (path: string, _options: RequestInit) =>
    Response.json(path === "/api/status-pages"
      ? [{ ...page, service_count: 2, announcement_count: 0 }]
      : { ...page, revision: page.revision + 1 }),
  )
  vi.stubGlobal("fetch", fetch)
  const refresh = vi.fn()
  await act(() => root.render(<StatusPages monitors={[]} revision={0} refresh={refresh} close={vi.fn()} />))
  await act(() => button("发布").click())
  expect(fetch).toHaveBeenCalledOnce()
  await act(() => button("确认发布").click())
  expect(document.body.textContent).toContain("状态页已变更")
  expect(refresh).toHaveBeenCalledOnce()
  expect(fetch.mock.calls.map(([path, req]) => [path, req.method])).toEqual([
    ["/api/status-pages", "GET"], ["/api/status-pages/4", "GET"],
  ])
})

test("仅在子页公开的服务显示可访问的链接，草稿只显示名称", async () => {
  const monitor = {
    status_pages: [
      { slug: "shop", title: "商店", published: true, name: "网店" },
      { slug: "service", title: "服务", published: false, name: "商城" },
    ],
  } as Monitor
  await act(() => root.render(<dl><StatusPageLinks monitor={monitor} /></dl>))
  expect(container.textContent).not.toContain("未公开")
  expect(container.textContent).toContain("商城（草稿）")
  expect([...container.querySelectorAll("a")].map((a) => a.getAttribute("href"))).toEqual(["/status/shop"])
})

test("新选监控不沿用内部名称或默认页别名，移除后可重新选择", async () => {
  const monitors = [{ id: 7, config: { kind: "http", name: "内部接口", public_name: "已有别名" } }] as Monitor[]
  await act(() => root.render(<StatusPageForm monitors={monitors} saved={vi.fn()} close={vi.fn()} />))
  const select = document.querySelector<HTMLElement>('[aria-label="选择监控"]')!
  await act(() => select.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true })))
  await act(() => document.querySelector<HTMLElement>('[role="option"]')!.click())
  await act(() => button("添加服务").click())
  const alias = input("service-name-7")
  expect(alias.value).toBe("")
  expect(alias.validity.valueMissing).toBe(true)
  await act(() => document.querySelector<HTMLButtonElement>('button[aria-label="移除 内部接口 #7"]')!.click())
  expect(input("service-name-7")).toBeNull()
  expect(document.body.textContent).toContain("选择监控")
})

test.each(["发布", "下线", "删除"])("仅子页提供%s操作，确认后才发送请求", async (action) => {
  const child = { ...page, published: action !== "发布" }
  const pages = [{ ...page, id: 1, title: "默认", slug: "", published: true }, child]
  const fetch = vi.fn(async (path: string, options: RequestInit) => {
    if (options.method === "DELETE") return new Response(null, { status: 204 })
    return Response.json(path === "/api/status-pages"
      ? pages.map((p) => ({ ...p, service_count: 2, announcement_count: 0 }))
      : child)
  })
  vi.stubGlobal("fetch", fetch)
  const refresh = vi.fn()
  await act(() => root.render(<StatusPages monitors={[]} revision={0} refresh={refresh} close={vi.fn()} />))
  const primary = container.querySelector(".status-page-row")!
  expect(primary.textContent).toContain("默认页")
  expect(primary.querySelectorAll(".actions button")).toHaveLength(1)
  const trigger = action === "删除" ? document.querySelector<HTMLButtonElement>('[aria-label="删除 接口服务"]')! : button(action)
  await act(() => trigger.click())
  expect(fetch).toHaveBeenCalledOnce()
  await act(() => button("确认" + action).click())
  const [path, request] = fetch.mock.calls.at(-1)!
  if (action === "删除") {
    expect(path).toBe("/api/status-pages/4?revision=3")
    expect(request.method).toBe("DELETE")
    expect(request.body).toBeUndefined()
  } else {
    expect(path).toBe("/api/status-pages/4")
    expect(request.method).toBe("PUT")
    const { id, ...original } = child
    expect(JSON.parse(String(request.body))).toEqual({ ...original, published: !child.published })
  }
  expect(refresh).toHaveBeenCalledOnce()
})

test("删除确认期间草稿被发布，仍提交原版本并显示冲突", async () => {
  const fetch = vi.fn(async (_path: string, options: RequestInit) => {
    if (options.method === "DELETE") return Response.json({ message: "状态页已更改，请刷新后重试" }, { status: 409 })
    return Response.json([{ ...current, service_count: 2, announcement_count: 0 }])
  })
  let current = page
  vi.stubGlobal("fetch", fetch)
  const render = (feed: number) => act(() => root.render(
    <StatusPages monitors={[]} revision={0} feed={feed} refresh={vi.fn()} close={vi.fn()} />,
  ))
  await render(0)
  await act(() => document.querySelector<HTMLButtonElement>('[aria-label="删除 接口服务"]')!.click())
  current = { ...page, published: true, revision: 4 }
  await render(1)
  expect(container.textContent).toContain("已发布")
  await act(() => button("确认删除").click())
  expect(fetch).toHaveBeenLastCalledWith("/api/status-pages/4?revision=3", expect.objectContaining({ method: "DELETE" }))
  expect(document.body.textContent).toContain("状态页已更改，请刷新后重试")
  expect(button("确认删除")).toBeDefined()
})
