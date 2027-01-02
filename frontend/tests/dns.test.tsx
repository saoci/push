import { act, type ReactNode } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, expect, test, vi } from "vitest"
import { type Channel } from "../src/api"
import { DnsAccountForm, RemoveAccount, ZoneGroup } from "../src/components/DnsAccount"
import { DnsChanges } from "../src/components/DnsChanges"
import { DnsRecordForm, type EditRecords } from "../src/components/DnsRecordForm"
import { DnsRecords } from "../src/components/DnsRecords"
import { pages } from "../src/components/Navigation"
import { PageLayout } from "../src/components/PageHeader"
import {
  domains, type DnsAccount, type DnsEvent, type DnsIndex, type DnsListing, type DnsProvider, type DnsRecord,
} from "../src/dns"
import Dns from "../src/pages/Dns"

Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })

const channel = {
  id: 33, name: "值班组", kind: "group", enabled: true, is_default: true, members: [],
} as unknown as Channel
const spec: DnsProvider = {
  key: "test", name: "测试服务", note: "测试限制", types: ["A", "AAAA", "MX", "TXT"],
  fields: [
    { key: "endpoint", label: "服务地址", optional: false, secret: false, choices: [] },
    { key: "key", label: "密钥", optional: false, secret: true, choices: [] },
    { key: "region", label: "接入点", optional: false, secret: false, choices: [["cn", "国内"], ["intl", "国际"]] },
  ],
  min_ttl: 60, auto_ttl: false, status: true, weight: true, remark: true, proxy: false, scope: "record",
}
const account: DnsAccount = {
  id: 17, name: "生产", provider: spec.key, config: { endpoint: "https://dns.test", region: "intl" },
  notify: true, channel_id: 33, watch: true, synced_at: 1800000000, revision: 13, error: "",
}
const zone = {
  id: 5, account_id: 17, name: "example.com", group: "服务", revision: 7, count: 2, synced_at: 1800000000,
}
const index: DnsIndex = {
  accounts: [account, { ...account, id: 18, name: "测试" }],
  zones: [zone, { ...zone, id: 6 }, { ...zone, id: 7, account_id: 18, name: "other.example", group: "" }],
  providers: [spec], allow_local: false,
}
const row: DnsRecord = {
  id: "rec/1", type: "A", name: "www", value: "192.0.2.1", ttl: 300, weight: 4, priority: null,
  remark: "网站", enabled: true, proxied: false, readonly: false, line: "99",
}
const listing: DnsListing = {
  version: "v1", synced_at: 1800000000, stale: false, error: "", min_ttl: 120,
  lines: [{ id: "", name: "默认" }, { id: "99", name: "境外" }],
  records: [row, { ...row, id: "rec2", name: "api", value: "192.0.2.2", enabled: false }],
}
const pageData = {
  ...listing, zone_name: zone.name, account_id: account.id,
  account_revision: account.revision, capabilities: spec,
}
const otherPage = { ...pageData, zone_name: "other.example", account_id: 18 }
const success = { id: 1, status: "success", error: "", completed: 1, total: 1 }
const renderRecords = (selected: number, revision = 0) => (
  <DnsRecords
    zones={domains(index)} selected={selected} select={vi.fn()} revision={revision}
    blocked={false} reload={vi.fn()} hasAccounts addAccount={vi.fn()}
  />
)
let root: Root
let container: HTMLElement
const animations = Object.getOwnPropertyDescriptor(Element.prototype, "getAnimations")

beforeEach(() => {
  vi.stubGlobal("scrollTo", vi.fn())
  // Kumo observes its dialog scroller. jsdom has no layout.
  vi.stubGlobal("ResizeObserver", class {
    observe() {}
    unobserve() {}
    disconnect() {}
  })
  if (!animations) Object.defineProperty(Element.prototype, "getAnimations", { configurable: true, value: () => [] })
  container = document.createElement("div")
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(() => root.unmount())
  container.remove()
  vi.useRealTimers()
  vi.unstubAllGlobals()
  if (!animations) Reflect.deleteProperty(Element.prototype, "getAnimations")
})

const mount = (element: ReactNode) => act(async () => root.render(element))
const button = (label: string) => [...document.querySelectorAll("button")].find((b) => b.textContent === label)!
const input = (name: string) => document.querySelector<HTMLInputElement>('[name="' + name + '"]')!
const click = (label: string) => act(async () => button(label).click())
const byLabel = (label: string) => document.querySelector<HTMLElement>('[aria-label="' + label + '"]')!
const submit = (id: string) => act(async () => document.querySelector<HTMLFormElement>("form#" + id)!.requestSubmit())
const json = (request: RequestInit) => JSON.parse(String(request.body))

async function change(field: HTMLInputElement, value: string) {
  await act(async () => {
    const proto = field instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype
    Object.getOwnPropertyDescriptor(proto, "value")!.set!.call(field, value)
    field.dispatchEvent(new InputEvent("input", { bubbles: true, inputType: value ? "insertText" : "deleteContentBackward" }))
  })
}

async function menuItem(trigger: HTMLElement, label: string) {
  await act(() => trigger.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true })))
  return [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')].find((e) => e.textContent === label)!
}

async function batchAction(label: string) {
  const action = await menuItem(button("批量操作"), label)
  await act(() => action.click())
}

async function option(label: string, value: string) {
  await act(() => byLabel(label).dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true })))
  const item = [...document.querySelectorAll<HTMLElement>('[role="option"]')].find((e) => e.textContent === value)!
  await act(() => item.click())
}

function dnsPage(section: "#dns" | "#dns/accounts" | "#dns/changes" = "#dns") {
  const page = pages.find((p) => p.hash === section)!
  return (
    <PageLayout label={page.title} parent={page.parent}>
      <Dns key={section} section={section} channels={[channel]} revision={0} />
    </PageLayout>
  )
}

test("DNS 页头使用子导航而非标签，无账号时可以直接添加并隐藏不可用操作", async () => {
  vi.stubGlobal("fetch", async () => Response.json({ ...index, accounts: [], zones: [] }))
  await mount(dnsPage())
  const path = container.querySelector('nav[aria-label="页面路径"]')!
  expect(path.querySelector("a")?.getAttribute("href")).toBe("#overview")
  expect(path.querySelector('[aria-current="page"]')?.textContent).toBe("DNS 管理")
  const header = container.querySelector(".page-header")!
  expect(container.querySelector('[role="tablist"]')).toBeNull()
  expect(pages.filter((p) => p.parent?.hash === "#dns").map((p) => p.title)).toEqual(["服务商", "记录"])
  expect(container.textContent).not.toContain("批量查询时间")
  expect(container.textContent).not.toContain("同步域名")
  expect(header.contains(button("添加账号"))).toBe(true)
  await click("添加账号")
  expect(document.querySelector("form#dns-account")).not.toBeNull()
})

test("DNS 管理进入域名列表，重名区域按本地编号区分，筛选后仅打开所选域名", async () => {
  const fetch = vi.fn(async (path: string) => Response.json(path === "/api/dns" ? index : otherPage))
  vi.stubGlobal("fetch", fetch)
  expect(pages.find((p) => p.hash === "#dns")?.title).toBe("DNS 管理")
  await mount(dnsPage())
  expect(container.textContent).toContain("example.com #5")
  expect(container.textContent).toContain("example.com #6")
  expect(container.textContent).toContain("共 3 个域名")
  expect(byLabel("管理解析 example.com #5 · 生产").tagName).toBe("BUTTON")
  expect(byLabel("查询时间 example.com #6 · 生产").textContent).toBe("查询时间")
  await change(byLabel("搜索域名或备注") as HTMLInputElement, "OTHER")
  expect(container.textContent).not.toContain("example.com")
  await act(() => byLabel("管理解析 other.example · 测试").click())
  expect(window.scrollTo).toHaveBeenCalledWith(0, 0)
  expect(button("返回域名列表")).toBeDefined()
  expect(byLabel("搜索域名或备注")).toBeNull()
  expect(fetch.mock.calls.map(([path]) => path)).toEqual(["/api/dns", "/api/dns/zones/7/records"])
  expect(container.textContent).toContain("192.0.2.2")
  expect(byLabel("选择域名").textContent).toContain("测试")
})

test("账号编辑留空密钥保留旧值，同时携带版本、群组与外部检查开关", async () => {
  const fetch = vi.fn(async (path: string, _options: RequestInit) =>
    Response.json(path.endsWith("verify") ? { count: 5 } : account),
  )
  vi.stubGlobal("fetch", fetch)
  const saved = vi.fn()
  await mount(<DnsAccountForm account={account} index={index} channels={[channel]} close={vi.fn()} saved={saved} />)
  expect(input("key").value).toBe("")
  expect(input("key").type).toBe("password")
  expect(input("key").required).toBe(false)
  await click("验证连接")
  const [path, req] = fetch.mock.calls[0]
  expect(path).toBe("/api/dns/accounts/verify")
  expect(json(req)).toEqual({ provider: "test", id: 17, revision: 13, config: account.config })
  expect(document.body.textContent).toContain("验证成功，可访问 5 个域名")
  await submit("dns-account")
  expect(fetch.mock.calls[1][0]).toBe("/api/dns/accounts/17")
  expect(fetch.mock.calls[1][1].method).toBe("PUT")
  expect(json(fetch.mock.calls[1][1])).toEqual({
    provider: "test", name: "生产", config: account.config, revision: 13, notify: true, channel_id: 33, watch: true,
  })
  expect(saved).toHaveBeenCalledOnce()
})

test("更换服务地址后清空之前输入的密钥，不向新地址发送旧凭据", async () => {
  const fetch = vi.fn(async (_path: string, _options: RequestInit) => Response.json({ count: 1 }))
  vi.stubGlobal("fetch", fetch)
  await mount(<DnsAccountForm account={account} index={index} channels={[channel]} close={vi.fn()} saved={vi.fn()} />)
  await change(input("key"), "old")
  await change(input("endpoint"), "https://new.test")
  expect(input("key").value).toBe("")
  expect(input("key").required).toBe(true)
  await click("验证连接")
  await submit("dns-account")
  expect(fetch).not.toHaveBeenCalled()
  await change(input("key"), "new")
  await click("验证连接")
  expect(json(fetch.mock.calls[0][1]).config).toEqual({ endpoint: "https://new.test", region: "intl", key: "new" })
})

test("选择已有分组后提交所选名称", async () => {
  const fetch = vi.fn(async (_path: string, _options: RequestInit) => new Response(null, { status: 204 }))
  vi.stubGlobal("fetch", fetch)
  await mount(<ZoneGroup zone={zone} account={account.name} groups={["服务", "生产"]} close={vi.fn()} saved={vi.fn()} />)
  await change(input("group"), "生")
  const option = document.querySelector<HTMLElement>('[role="option"]')!
  expect(option.textContent).toBe("生产")
  await act(() => option.click())
  expect(input("group").value).toBe("生产")
  await submit("dns-group")
  expect(json(fetch.mock.calls[0][1])).toEqual({ group: "生产", revision: zone.revision })
})

test.each([" 新名称 ", ""])("有候选分组时仍可输入新名称或留空移出分组：%j", async (value) => {
  const fetch = vi.fn(async (_path: string, _options: RequestInit) => new Response(null, { status: 204 }))
  vi.stubGlobal("fetch", fetch)
  await mount(<ZoneGroup zone={zone} account={account.name} groups={["服务", "生产"]} close={vi.fn()} saved={vi.fn()} />)
  expect(input("group").value).toBe(zone.group)
  expect(input("group").maxLength).toBe(60)
  await change(input("group"), value)
  await submit("dns-group")
  expect(json(fetch.mock.calls[0][1])).toEqual({ group: value.trim(), revision: zone.revision })
})

test("分组保存和删除账号只向本地资源提交对应版本", async () => {
  const fetch = vi.fn(async (_path: string, _options: RequestInit) => new Response(null, { status: 204 }))
  vi.stubGlobal("fetch", fetch)
  await mount(<ZoneGroup zone={zone} account={account.name} groups={[]} close={vi.fn()} saved={vi.fn()} />)
  input("group").value = "  客户端 "
  await submit("dns-group")
  await mount(<RemoveAccount account={account} close={vi.fn()} saved={vi.fn()} />)
  expect(fetch).toHaveBeenCalledOnce()
  expect(document.body.textContent).toContain("服务商上的域名和解析记录会保留")
  await click("确认移除")
  expect(fetch.mock.calls.map(([path, opts]) => [path, opts.method, json(opts)])).toEqual([
    ["/api/dns/zones/5", "PUT", { group: "客户端", revision: 7 }],
    ["/api/dns/accounts/17", "DELETE", { revision: 13 }],
  ])
})
test("服务商切换不会保留其他服务商的凭据，新账号默认跟随通道并选择 API 首选项", async () => {
  const fetch = vi.fn(async (_path: string, _opts: RequestInit) => Response.json(account))
  vi.stubGlobal("fetch", fetch)
  const other = { ...spec, key: "other", name: "其他服务", fields: spec.fields.slice(1) }
  await mount(
    <DnsAccountForm
      index={{ ...index, providers: [spec, other] }} channels={[channel]} close={vi.fn()} saved={vi.fn()}
    />,
  )
  await change(input("key"), "wrong")
  await option("服务商", "其他服务")
  expect(input("key").value).toBe("")
  expect(input("endpoint")).toBeNull()
  await change(input("key"), "fresh")
  input("name").value = "本地"
  await submit("dns-account")
  expect(fetch.mock.calls[0][0]).toBe("/api/dns/accounts")
  expect(json(fetch.mock.calls[0][1])).toEqual({
    name: "本地", provider: "other", config: { key: "fresh", region: "cn" },
    notify: true, channel_id: null, watch: false,
  })
})

test("切换域名丢弃迟到的旧响应，过期快照和只读记录禁止修改", async () => {
  const replies: ((r: Response) => void)[] = []
  vi.stubGlobal("fetch", () => new Promise<Response>((resolve) => replies.push(resolve)))
  await mount(renderRecords(5))
  await mount(renderRecords(7))
  await act(async () => replies[1](Response.json({ ...otherPage, stale: true, error: "暂时不可用" })))
  await act(async () => replies[0](Response.json({ ...pageData, records: [{ ...row, value: "192.0.2.99" }] })))
  expect(container.textContent).toContain("192.0.2.1")
  expect(container.textContent).not.toContain("192.0.2.99")
  expect(container.textContent).toContain("暂时不可用")
  expect(button("编辑").disabled).toBe(true)
  expect(button("添加记录").disabled).toBe(true)
  await click("刷新解析")
  await act(async () => replies[2](Response.json({ ...otherPage, records: [{ ...row, readonly: true }] })))
  expect(button("添加记录").disabled).toBe(false)
  expect(button("编辑")).toBeUndefined()
  expect(container.textContent).toContain("只读")
})

test("批量改 IP 先检查地址和差异，提交时保留状态、线路及权重，并显示部分完成", async () => {
  const fetch = vi.fn(async (path: string, _options: RequestInit) => {
    if (path.endsWith("/records")) return Response.json(pageData)
    return Response.json({ id: 32, status: "partial", completed: 1, total: 2, error: "服务商拒绝第二条" })
  })
  vi.stubGlobal("fetch", fetch)
  await mount(renderRecords(5))
  await act(async () => byLabel("选择本页可编辑记录").click())
  await click("批量修改 IP")
  await change(input("value"), "192.0.2.256")
  await submit("dns-record")
  expect(document.body.textContent).toContain("请填写有效的 IPv4")
  await change(input("value"), "192.0.2.8")
  await submit("dns-record")
  expect(fetch).toHaveBeenCalledOnce()
  const summary = document.querySelector(".dns-review")!
  expect(document.activeElement).toBe(summary)
  expect(summary.textContent).toContain("example.com")
  expect(summary.textContent).toContain("192.0.2.1 → 192.0.2.8")
  expect(summary.textContent).toContain("192.0.2.2 → 192.0.2.8")
  expect(summary.textContent).toContain("已完成的操作会保留")
  await click("提交变更")
  const [path, req] = fetch.mock.calls[1]
  expect(path).toBe("/api/dns/zones/5/changes")
  expect(req.method).toBe("POST")
  expect(json(req)).toEqual({
    version: "v1", changes: listing.records.map((r) => ({ action: "update", record: { ...r, value: "192.0.2.8" } })),
  })
  expect(container.textContent).toContain("部分完成")
  expect(container.textContent).toContain("已完成 1 / 2")
  expect(container.textContent).toContain("服务商拒绝第二条")
})

function editor(mode: EditRecords["mode"], provider = spec, snapshot = listing) {
  const done = vi.fn()
  const reload = vi.fn()
  const zone = { ...domains(index)[0], provider }
  const ui = (
    <DnsRecordForm
      zone={zone} edit={{ mode, records: mode === "create" ? [] : [snapshot.records[0]], snapshot }}
      blocked={false} close={vi.fn()} reload={reload} done={done}
    />
  )
  return { ui, done, reload }
}

test("版本冲突只刷新读取，保留用户核对过的输入，不使用新版本自动提交", async () => {
  const fetch = vi.fn(async () => Response.json({ message: "记录版本冲突" }, { status: 409 }))
  vi.stubGlobal("fetch", fetch)
  const { ui, reload, done } = editor("update")
  await mount(ui)
  await change(input("value"), "192.0.2.10")
  await submit("dns-record")
  expect(document.body.textContent).toContain("example.com #5")
  expect(document.body.textContent).toContain("测试服务 · 生产")
  expect(fetch).not.toHaveBeenCalled()
  await click("提交变更")
  expect(reload).toHaveBeenCalledOnce()
  expect(document.body.textContent).toContain("记录版本冲突")
  expect(document.body.textContent).toContain("192.0.2.10")
  expect(button("提交变更").disabled).toBe(true)
  await click("提交变更")
  expect(fetch).toHaveBeenCalledOnce()
  expect(done).not.toHaveBeenCalled()
})

test("复制为新记录重置标识，MX 优先级独立提交，保留原线路", async () => {
  const fetch = vi.fn(async (_path: string, _opts: RequestInit) => Response.json(success))
  vi.stubGlobal("fetch", fetch)
  const { ui } = editor("copy")
  await mount(ui)
  await option("记录类型", "MX")
  await change(input("value"), "mail.example.com")
  await change(input("priority"), "30")
  await submit("dns-record")
  expect(document.body.textContent).toContain("MX 优先级")
  await click("提交变更")
  expect(json(fetch.mock.calls[0][1])).toEqual({
    version: "v1",
    changes: [{ action: "create", record: {
      ...row, type: "MX", id: "", priority: 30, value: "mail.example.com",
    } }],
  })
})

test.each(["cloudflare", "aliyunesa"])("%s 新增时开启代理强制自动 TTL，默认使用第一条可用线路", async (key) => {
  const fetch = vi.fn(async (_path: string, _opts: RequestInit) => Response.json(success))
  vi.stubGlobal("fetch", fetch)
  const { ui } = editor("create", { ...spec, key, auto_ttl: true, proxy: true, status: false })
  await mount(ui)
  const switches = document.querySelectorAll<HTMLElement>('[role="switch"]')
  expect(switches).toHaveLength(2)
  if (key === "cloudflare") await act(async () => switches[1].click())
  await change(input("ttl"), "1200")
  await act(async () => switches[0].click())
  expect(input("ttl")).toBeNull()
  await change(input("value"), "192.0.2.11")
  await submit("dns-record")
  await click("提交变更")
  expect(json(fetch.mock.calls[0][1]).changes[0].record).toMatchObject({
    name: "@", id: "", type: "A", value: "192.0.2.11", ttl: 0, proxied: true, line: "",
  })
})

test.each(["toggle", "delete"] as const)("启停与删除必须确认，发送 %s 的唯一操作，断网时不重试", async (mode) => {
  const fetch = vi.fn(async (_path: string, _options: RequestInit) => { throw new Error("offline") })
  vi.stubGlobal("fetch", fetch)
  const { ui, done } = editor(mode)
  await mount(ui)
  expect(document.body.textContent).toContain("192.0.2.1")
  expect(fetch).not.toHaveBeenCalled()
  await click(mode === "toggle" ? "停用记录" : "确认删除")
  expect(fetch).toHaveBeenCalledOnce()
  expect(json(fetch.mock.calls[0][1])).toEqual({
    version: "v1", changes: [mode === "toggle"
      ? { action: "update", record: { ...row, enabled: false } }
      : { action: "delete", id: row.id }],
  })
  expect(done).toHaveBeenCalledWith(expect.stringContaining("结果未确认"))
})

test("区分本地分组变更和账号设置，不把它们标成解析修改", async () => {
  const local: DnsEvent = {
    id: 123, account_id: 17, account: account.name, provider: spec.key, zone: zone.name,
    action: "account", status: "success", notification: "off", at: 1800000000,
    error: "", notify_error: "", batch: null, completed: 0, total: 0, details: [],
  }
  vi.stubGlobal("fetch", vi.fn(async () => Response.json({
    total: 2, items: [local, { ...local, id: 122, zone: "" }],
  })))
  await mount(<DnsChanges index={index} revision={0} />)
  const rows = Array.from(document.querySelectorAll("tbody tr"), (row) => row.textContent)
  expect(rows[0]).toContain("设置分组")
  expect(rows[1]).toContain("账号设置")
  expect(byLabel("查看 example.com 的变更 #123").textContent).toBe("查看")
  expect(byLabel("查看 生产 的变更 #122").textContent).toBe("查看")
})

test("等待通知时刷新变更记录，详情同步展示送达结果，离开后停止轮询", async () => {
  vi.useFakeTimers()
  const event: DnsEvent = {
    id: 123, account_id: 17, account: account.name, provider: spec.key, zone: zone.name,
    action: "external", status: "success", notification: "pending", at: 1800000000,
    error: "", notify_error: "", batch: null, completed: 1, total: 1,
    details: [{ before: row, after: { ...row, value: "192.0.2.10" } }],
  }
  const fetch = vi.fn(async (_path: string) => Response.json({ total: 1, items: [event] }))
  vi.stubGlobal("fetch", fetch)
  await mount(<DnsChanges index={index} revision={0} />)
  expect(fetch.mock.calls[0][0]).toBe("/api/dns/changes?page=1&limit=20")
  await click("查看")
  expect(document.body.textContent).toContain("外部变更")
  expect(document.body.textContent).toContain("192.0.2.1 → 192.0.2.10")
  expect(document.body.textContent).toContain("推送通知 · 待发送")
  event.notification = "success"
  await act(async () => { await vi.advanceTimersByTimeAsync(15000) })
  expect(document.body.textContent).toContain("推送通知 · 已送达")
  await mount(null)
  await act(async () => { await vi.advanceTimersByTimeAsync(30000) })
  expect(fetch).toHaveBeenCalledTimes(2)
})
test("ESA 代理记录保留手动 TTL 和只读属性，名称不能原地更改", async () => {
  const fetch = vi.fn(async (_path: string, _opts: RequestInit) => Response.json(success))
  vi.stubGlobal("fetch", fetch)
  const original = { ...row, proxied: true, ttl: 900 }
  const { ui, done } = editor(
    "update", { ...spec, key: "aliyunesa", auto_ttl: true, proxy: true, weight: false },
    { ...listing, records: [original] },
  )
  await mount(ui)
  expect(input("name").disabled).toBe(true)
  expect(input("ttl").value).toBe("900")
  expect(input("ttl").disabled).toBe(true)
  await change(input("value"), "192.0.2.18")
  await submit("dns-record")
  expect(document.querySelector(".dns-review")?.textContent).toContain("境外 (99)")
  await click("提交变更")
  expect(json(fetch.mock.calls[0][1]).changes[0].record).toEqual({ ...original, value: "192.0.2.18" })
  expect(done).toHaveBeenCalledWith(success)
})

test("服务端预检失败可返回修改，再次确认后才重新提交，缺失回执提示未确认", async () => {
  const fetch = vi.fn()
    .mockResolvedValueOnce(Response.json({ message: "套餐限制" }, { status: 400 }))
    .mockResolvedValueOnce(Response.json({ status: "success" }))
  vi.stubGlobal("fetch", fetch)
  const { ui, done } = editor("update")
  await mount(ui)
  await change(input("value"), "192.0.2.19")
  await submit("dns-record")
  await click("提交变更")
  expect(document.body.textContent).toContain("套餐限制")
  await click("返回修改")
  expect(input("value").value).toBe("192.0.2.19")
  await change(input("value"), "192.0.2.20")
  await submit("dns-record")
  expect(fetch).toHaveBeenCalledOnce()
  await click("提交变更")
  expect(done).toHaveBeenCalledWith(expect.stringContaining("结果未确认"))
  expect(fetch).toHaveBeenCalledTimes(2)
})
test("页头同步只处理当前子页面筛选出的账号", async () => {
  const fetch = vi.fn(async (path: string) => Response.json(path === "/api/dns" ? index : { count: 1 }))
  vi.stubGlobal("fetch", fetch)
  await mount(dnsPage("#dns/accounts"))
  await change(byLabel("搜索账号") as HTMLInputElement, "生产")
  await click("同步域名")
  await mount(dnsPage())
  await option("筛选账号", "测试")
  await click("同步域名")
  expect(fetch.mock.calls.map(([path]) => path).filter((path) => path.endsWith("/sync"))).toEqual([
    "/api/dns/accounts/17/sync", "/api/dns/accounts/18/sync",
  ])
})

test("同步逐账号执行，首个失败后继续同步并展示失败账号", async () => {
  let resolve!: (response: Response) => void
  const fetch = vi.fn(async (path: string) => {
    if (path === "/api/dns") return Response.json(index)
    if (path.endsWith("/17/sync")) return new Promise<Response>((finish) => { resolve = finish })
    return Response.json({ count: 3 })
  })
  vi.stubGlobal("fetch", fetch)
  await mount(dnsPage())
  await click("同步域名")
  expect(fetch.mock.calls.map(([path]) => path)).toEqual(["/api/dns", "/api/dns/accounts/17/sync"])
  await act(async () => resolve(Response.json({ message: "凭据过期" }, { status: 502 })))
  expect(fetch.mock.calls.map(([path]) => path)).toEqual([
    "/api/dns", "/api/dns/accounts/17/sync", "/api/dns/accounts/18/sync", "/api/dns",
  ])
  expect(container.textContent).toContain("生产 · 凭据过期")
})

test("首次读取解析后返回域名页会刷新快照计数并保留筛选条件", async () => {
  let count: number | null = null
  const fetch = vi.fn(async (path: string) => {
    if (path === "/api/dns") return Response.json({ ...index, zones: [{ ...zone, count }, index.zones[2]] })
    count = 46
    return Response.json(pageData)
  })
  vi.stubGlobal("fetch", fetch)
  await mount(dnsPage())
  await change(byLabel("搜索域名或备注") as HTMLInputElement, "example.com")
  await act(() => container.querySelector<HTMLElement>("tbody td:nth-child(2)")!.click())
  await click("返回域名列表")
  expect(fetch.mock.calls.map(([path]) => path)).toEqual(["/api/dns", "/api/dns/zones/5/records", "/api/dns"])
  expect(container.textContent).toContain("共 1 个域名")
  expect(byLabel("记录数 46").textContent).toBe("46")
})

test.each([{ zone_name: "moved.example" }, { account_id: 90 }, { account_revision: 14 }])(
  "已有窗口遇到新绑定 %j 时不展示另一域名的数据并要求重新选择",
  async (rebound) => {
    const fetch = vi.fn(async (path: string) => Response.json(path === "/api/dns" ? index : { ...pageData, ...rebound }))
    vi.stubGlobal("fetch", fetch)
    await mount(dnsPage())
    await act(() => byLabel("管理解析 example.com #5 · 生产").click())
    expect(container.textContent).not.toContain("192.0.2.1")
    expect(button("添加记录")).toBeUndefined()
    expect(container.textContent).toContain("请选择要管理的域名")
    expect(fetch.mock.calls.map(([path]) => path)).toEqual(["/api/dns", "/api/dns/zones/5/records", "/api/dns"])
  },
)

test("移除 AWS 临时令牌时验证和保存都显式清除，其他密钥继续沿用", async () => {
  const fetch = vi.fn(async (_path: string, _opts: RequestInit) => Response.json({ count: 1 }))
  vi.stubGlobal("fetch", fetch)
  const provider = { ...spec, fields: [
    ...spec.fields, { key: "session_token", label: "Session Token", secret: true, optional: true, choices: [] },
  ] }
  await mount(<DnsAccountForm
    account={account} index={{ ...index, providers: [provider] }} channels={[channel]} close={vi.fn()} saved={vi.fn()}
  />)
  await change(input("session_token"), "unsaved")
  await act(async () => byLabel("移除已保存的 Session Token").click())
  expect(input("session_token")).toBeNull()
  await click("验证连接")
  await submit("dns-account")
  expect(fetch).toHaveBeenCalledTimes(2)
  for (const [, opts] of fetch.mock.calls) {
    expect(json(opts).config).toEqual(account.config)
    expect(json(opts).clear_secrets).toEqual(["session_token"])
  }
})

test("只读区域采用记录接口返回的实际能力，隐藏写操作并说明原因", async () => {
  const capabilities = { ...spec, types: [], note: "从区域只支持查看。" }
  vi.stubGlobal("fetch", async () => Response.json({ ...pageData, capabilities }))
  await mount(renderRecords(5))
  expect(container.textContent).toContain(capabilities.note)
  expect(button("添加记录")?.disabled).toBe(true)
  expect(button("编辑")).toBeUndefined()
  expect(container.querySelectorAll('[role="checkbox"]:not([disabled]):not([aria-disabled="true"])')).toHaveLength(0)
})

test("长 TXT 仅折叠列表展示，编辑和确认保留全部空白与正文", async () => {
  const value = "  v=spf1 " + "长值".repeat(100) + "  "
  const txt = { ...row, type: "TXT", value }
  vi.stubGlobal("fetch", async () => Response.json({ ...pageData, records: [txt] }))
  await mount(renderRecords(5))
  expect(container.querySelector(".dns-value-preview")?.textContent).toEqual(value)
  expect(button("展开记录值").getAttribute("aria-expanded")).toBe("false")
  expect(byLabel("展开记录值 www TXT")).toBe(button("展开记录值"))
  await click("展开记录值")
  expect(container.querySelector(".dns-value-preview")).toBeNull()
  expect(container.querySelector(".body-text")?.textContent).toEqual(value)
  expect(byLabel("收起记录值 www TXT")).toBe(button("收起记录值"))
  await click("收起记录值")
  expect(byLabel("编辑 www TXT 记录")).toBe(button("编辑"))
  await click("编辑")
  expect(input("value").value).toEqual(value)
  await change(input("value"), value + "a")
  await submit("dns-record")
  expect(document.querySelector(".dns-review")?.textContent).toContain(value + "a")
})

test("解析从域名行进入，可切换域名，重新进入域名页不会自动读取记录", async () => {
  const fetch = vi.fn(async (path: string) =>
    Response.json(path === "/api/dns" ? index : path.endsWith("/7/records") ? otherPage : pageData))
  vi.stubGlobal("fetch", fetch)
  await mount(dnsPage())
  expect(fetch.mock.calls.map(([path]) => path)).toEqual(["/api/dns"])
  await act(() => byLabel("管理解析 example.com #5 · 生产").click())
  expect(fetch.mock.calls.at(-1)?.[0]).toBe("/api/dns/zones/5/records")
  await option("选择域名", "other.example · 测试")
  expect(fetch.mock.calls.at(-1)?.[0]).toBe("/api/dns/zones/7/records")
  await mount(dnsPage("#dns/accounts"))
  expect(byLabel("搜索账号")).not.toBeNull()
  await mount(dnsPage())
  expect(container.querySelector(".dns-zones")).not.toBeNull()
  expect(fetch.mock.calls.filter(([path]) => path.endsWith("/records"))).toHaveLength(2)
})

test("记录子页展示变更历史，不挂载账号操作或发起解析请求", async () => {
  const fetch = vi.fn(async (path: string) => Response.json(path === "/api/dns" ? index : { total: 0, items: [] }))
  vi.stubGlobal("fetch", fetch)
  await mount(dnsPage("#dns/changes"))
  expect(byLabel("搜索域名、账号或主机记录")).not.toBeNull()
  expect(button("同步域名")).toBeUndefined()
  expect(button("添加账号")).toBeUndefined()
  expect(fetch.mock.calls.map(([path]) => path)).toEqual(["/api/dns", expect.stringMatching(/^\/api\/dns\/changes\?/)])
})

test("仅选定域名按搜索结果勾选，重新获取不自动选入新域名", async () => {
  const choices = [{ key: "one", name: "one.test" }, { key: "two", name: "two.test" }]
  const fetch = vi.fn(async (path: string, _req: RequestInit) =>
    Response.json(path.endsWith("verify") ? { count: choices.length, zones: choices } : account))
  vi.stubGlobal("fetch", fetch)
  await mount(<DnsAccountForm index={index} channels={[channel]} close={vi.fn()} saved={vi.fn()} />)
  input("name").value = "新账号"
  await change(input("endpoint"), "https://test.example")
  await change(input("key"), "first")
  await option("导入范围", "仅选定域名")
  await click("获取域名")
  await change(input("key"), "changed")
  expect(byLabel("搜索可导入的域名")).toBeNull()
  await submit("dns-account")
  expect(fetch).toHaveBeenCalledOnce()
  await click("获取域名")
  await change(byLabel("搜索可导入的域名") as HTMLInputElement, "two")
  await act(() => document.querySelector<HTMLElement>('.dns-import-head [role="checkbox"]')!.click())
  choices.push({ key: "three", name: "three.test" })
  await click("获取域名")
  expect(document.body.textContent).toContain("已选 1 / 3")
  await submit("dns-account")
  expect(json(fetch.mock.calls.at(-1)![1]).import).toEqual({ only: ["two"] })
})

test("查询到期日后开启提醒并保存备注，不写入服务商", async () => {
  const fetch = vi.fn(async (path: string, _req: RequestInit) => path.endsWith("registration")
    ? Response.json({ ...zone, expires_at: 2000000000 }) : new Response(null, { status: 204 }))
  vi.stubGlobal("fetch", fetch)
  await mount(<ZoneGroup zone={zone} account={account.name} groups={[]} notifications close={vi.fn()} saved={vi.fn()} />)
  const toggle = () => document.querySelector<HTMLButtonElement>('#dns-group [role="switch"]')!
  expect(toggle().disabled).toBe(true)
  await click("查询时间")
  expect(toggle().disabled).toBe(false)
  await act(() => toggle().click())
  await change(input("remark"), "  官网  ")
  await submit("dns-group")
  expect(fetch.mock.calls.map(([path, opts]) => [path, opts.method])).toEqual([
    ["/api/dns/zones/5/registration", "POST"], ["/api/dns/zones/5", "PUT"],
  ])
  expect(json(fetch.mock.calls[1][1])).toEqual({ revision: 7, group: "服务", remark: "官网", expiry_notify: true })
})

test("手动登记日期顺序错误后可更正并重新保存", async () => {
  const fetch = vi.fn(async (_path: string, _req: RequestInit) => new Response(null, { status: 204 }))
  vi.stubGlobal("fetch", fetch)
  await mount(<ZoneGroup zone={zone} account={account.name} groups={[]} notifications close={vi.fn()} saved={vi.fn()} />)
  await click("手动填写")
  await change(input("registered"), "2026-01-01T12:00")
  await change(input("expires"), "2025-01-01T12:00")
  await submit("dns-group")
  expect(fetch).not.toHaveBeenCalled()
  await change(input("expires"), "2028-01-01T12:00")
  await submit("dns-group")
  expect(json(fetch.mock.calls[0][1]).dates.expires_at).toBe(new Date("2028-01-01T12:00").getTime() / 1000)
})

test("批量查询覆盖筛选出的所有分页，跳过手动日期，完成后自动刷新", async () => {
  const matches = Array.from({ length: 22 }, (_, i) => ({
    ...zone, id: i + 10, name: i + ".site.example", manual_dates: i === 0,
  }))
  let pending = false
  let submitted = false
  const fetch = vi.fn(async (path: string, _opts: RequestInit) => {
    if (path === "/api/dns/zones/registration") {
      submitted = true
      pending = true
      return Response.json({ queued: 21 }, { status: 202 })
    }
    return Response.json({ ...index, zones: [zone, ...matches.map((z) => ({
      ...z, rdap_pending: pending && !z.manual_dates,
      expires_at: submitted && !pending && !z.manual_dates ? 2000000000 : null,
    }))] })
  })
  vi.stubGlobal("fetch", fetch)
  await mount(dnsPage())
  await change(byLabel("搜索域名或备注") as HTMLInputElement, ".site.example")
  vi.useFakeTimers()
  await batchAction("批量查询时间")
  const [path, request] = fetch.mock.calls[1]
  expect(path).toBe("/api/dns/zones/registration")
  expect(request.method).toBe("POST")
  expect(json(request)).toEqual({ ids: matches.slice(1).map((z) => z.id) })
  expect(container.textContent).toContain("剩余 21")
  expect(container.textContent).not.toContain("example.com")
  pending = false
  await act(() => vi.advanceTimersByTimeAsync(2200))
  expect(container.textContent).not.toContain("剩余 21")
  expect(container.textContent).toContain("2033-")
  const count = fetch.mock.calls.length
  await act(() => vi.advanceTimersByTimeAsync(4000))
  expect(fetch).toHaveBeenCalledTimes(count)
})

test("新导入的域名正在查询时可以一键提交其他域名", async () => {
  const data = { ...index, zones: [{ ...zone, rdap_pending: true }, index.zones[2]] }
  const fetch = vi.fn(async (path: string, _opts: RequestInit) =>
    Response.json(path === "/api/dns" ? data : { queued: 1 }))
  vi.stubGlobal("fetch", fetch)
  await mount(dnsPage())
  expect(container.textContent).toContain("剩余 1 个域名")
  await batchAction("批量查询时间")
  expect(json(fetch.mock.calls[1][1])).toEqual({ ids: [7] })
  const progress = await menuItem(button("批量操作"), "批量查询中…")
  expect(progress.textContent).toContain("批量查询中…")
  expect(progress.getAttribute("aria-disabled")).toBe("true")
  await act(() => progress.click())
  expect(fetch.mock.calls.filter(([path]) => path === "/api/dns/zones/registration")).toHaveLength(1)
})

test("域名列表只展示到期时间，不显示注册时间", async () => {
  const zones = [{ ...zone, registered_at: 1600000000, expires_at: 2000000000 }]
  vi.stubGlobal("fetch", async () => Response.json({ ...index, zones }))
  await mount(dnsPage())
  const table = container.querySelector("table")!
  expect(table.querySelector("thead")?.textContent).not.toContain("注册时间")
  expect(table.querySelector("tbody")?.textContent).not.toContain("注册")
  expect(table.querySelectorAll("tbody time")).toHaveLength(1)
  expect(table.querySelector("tbody time")?.textContent).toMatch(/^2033-/)
  expect(table.querySelectorAll("tbody td")).toHaveLength(table.querySelectorAll("thead th").length)
})

test("域名到期时间先排序再分页，未知时间始终在最后，支持恢复原顺序", async () => {
  const zones = Array.from({ length: 22 }, (_, i) => ({
    ...zone, id: 40 + i, name: "site-" + i + ".example", expires_at: i === 0 ? null : 2000000000 - i * 86400,
  }))
  vi.stubGlobal("fetch", async () => Response.json({ ...index, zones }))
  await mount(dnsPage())
  const first = () => container.querySelector("tbody tr td button")?.textContent
  const sort = async (direction: string) => {
    await act(() => container.querySelector<HTMLButtonElement>("thead .dns-expiry-sort")!.click())
    expect(container.querySelector("th[aria-sort]")?.getAttribute("aria-sort")).toBe(direction)
  }
  expect(first()).toBe("site-0.example")
  await sort("ascending")
  expect(first()).toBe("site-21.example")
  expect(container.textContent).not.toContain("site-0.example")
  await sort("descending")
  expect(first()).toBe("site-1.example")
  expect(container.textContent).not.toContain("site-0.example")
  await sort("none")
  expect(first()).toBe("site-0.example")
})

test("批量开启按所有筛选页选择并排除已开启、缺少日期、未启用通知和取消勾选的域名", async () => {
  const zones = Array.from({ length: 24 }, (_, i) => ({
    ...zone, id: 40 + i, name: "site-" + i + ".example", expires_at: i === 0 ? null : 2000000000,
    expiry_notify: i === 1, account_id: i === 2 ? 18 : 17,
  }))
  const data = { ...index, accounts: [account, { ...index.accounts[1], notify: false }], zones: [zone, ...zones] }
  const fetch = vi.fn(async (path: string, _opts: RequestInit) =>
    Response.json(path === "/api/dns" ? data : { updated: 20, skipped: 0 }))
  vi.stubGlobal("fetch", fetch)
  await mount(dnsPage())
  await change(byLabel("搜索域名或备注") as HTMLInputElement, "site-")
  await batchAction("批量提醒")
  expect(document.body.textContent).toContain("已选 24 / 24")
  expect(document.body.textContent).toContain("2 个域名缺少到期时间或未开启账号通知")
  await act(() => document.querySelectorAll<HTMLElement>('.dns-import-list [role="checkbox"]')[3].click())
  expect(document.body.textContent).toContain("将开启 20 个提醒")
  await click("确认开启")
  const [path, req] = fetch.mock.calls[1]
  expect(path).toBe("/api/dns/zones/expiry-notify")
  expect(req.method).toBe("PUT")
  expect(json(req)).toEqual({
    enabled: true,
    zones: zones.slice(4).map((z) => ({ id: z.id, revision: 7, account_revision: 13 })),
  })
  expect(fetch.mock.calls[2][0]).toBe("/api/dns")
})

test("批量提醒搜索时标明隐藏的勾选项，可以只保留结果中的勾选", async () => {
  const zones = index.zones.map((z) => ({ ...z, expires_at: 2000000000 }))
  vi.stubGlobal("fetch", async () => Response.json({ ...index, zones }))
  await mount(dnsPage())
  await batchAction("批量提醒")
  await change(byLabel("搜索域名或账号") as HTMLInputElement, "other")
  expect(document.body.textContent).toContain("搜索结果外已选 2 个")
  await click("取消勾选这 2 个")
  expect(document.body.textContent).toContain("已选 1 个域名，将开启 1 个提醒")
})

test("批量关闭包含已暂停的提醒，不修改原来就关闭的域名", async () => {
  const data = {
    ...index, accounts: [account, { ...index.accounts[1], notify: false }],
    zones: index.zones.map((z) => ({ ...z, expires_at: 2000000000, expiry_notify: z.id !== 6 })),
  }
  const fetch = vi.fn(async (path: string, _opts: RequestInit) =>
    Response.json(path === "/api/dns" ? data : { updated: 2, skipped: 0 }))
  vi.stubGlobal("fetch", fetch)
  await mount(dnsPage())
  await batchAction("批量提醒")
  await click("关闭提醒")
  expect(document.body.textContent).toContain("将关闭 2 个提醒")
  await click("确认关闭")
  expect(json(fetch.mock.calls[1][1])).toEqual({
    enabled: false,
    zones: [
      { id: 5, revision: 7, account_revision: 13 },
      { id: 7, revision: 7, account_revision: 13 },
    ],
  })
})

test("分组筛选折叠后显示条件数，重置后恢复所有域名", async () => {
  vi.stubGlobal("fetch", async () => Response.json(index))
  await mount(dnsPage())
  expect(byLabel("筛选分组")).toBeNull()
  await click("筛选")
  await option("筛选分组", "未分组")
  expect(container.textContent).toContain("共 1 个域名")
  await click("筛选 (1)")
  expect(byLabel("筛选分组")).toBeNull()
  expect(container.textContent).toContain("other.example")
  await click("筛选 (1)")
  await click("重置筛选")
  expect(container.textContent).toContain("共 3 个域名")
})

test("域名行内菜单只打开域名设置，不触发解析读取", async () => {
  const fetch = vi.fn(async () => Response.json(index))
  vi.stubGlobal("fetch", fetch)
  await mount(dnsPage())
  const item = await menuItem(byLabel("example.com #5 · 生产 的更多操作"), "域名设置")
  await act(() => item.click())
  expect(document.querySelector("form#dns-group")).not.toBeNull()
  expect(container.querySelector(".dns-zones")).not.toBeNull()
  expect(button("返回域名列表")).toBeUndefined()
  expect(fetch).toHaveBeenCalledOnce()
})

test("勾选解析记录不打开编辑表单，点击记录名称可单独编辑", async () => {
  vi.stubGlobal("fetch", async () => Response.json(pageData))
  await mount(renderRecords(5))
  await act(() => byLabel("选择 www A 记录").click())
  expect(container.textContent).toContain("已选 1 /")
  expect(document.querySelector("form#dns-record")).toBeNull()
  await act(() => container.querySelector<HTMLElement>("tbody td:nth-child(2)")!.click())
  expect(input("value").value).toBe(row.value)
})
