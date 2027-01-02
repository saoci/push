import { act, useState, type ReactNode } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, expect, test, vi } from "vitest"
import { Toasty } from "@cloudflare/kumo"
import type { Channel, Hook, Member, Message } from "../src/api"
import type { Monitor } from "../src/monitors"
import { GroupFields, ChannelFields, channelValues } from "../src/components/ChannelFields"
import { HistoryFilters, appendFilters, emptyFilters } from "../src/components/HistoryFilters"
import { messageFields } from "../src/components/MessageTemplates"
import { Composer, PendingSend } from "../src/components/Composer"
import { ShareLifetime, Sharing } from "../src/components/Sharing"
import { Backup } from "../src/components/Backup"
import { Brand, SiteContext } from "../src/components/Brand"
import { notify, toasts } from "../src/components/Common"
import { SiteSettings } from "../src/components/SiteSettings"
import { MonitorForm } from "../src/components/MonitorForm"
import { SecretField } from "../src/components/Secrets"
import { BatchDialog, BatchState } from "../src/components/BatchDetails"
import { trendSeries } from "../src/components/Trend"
import { hookPresets, sampleFor } from "../src/pages/hookPresets"

Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })
const channel: Channel = {
  id: 3, name: "值班", kind: "websocket", members: [], enabled: true,
  is_default: false, note: "", created_at: 0, has_token: false, signed: false,
  config: {
    server: "", port: 0, tls: "", username: "", from: "", app_id: "", agent_id: "",
    template_id: "", region: "", client: "", template: null, receipt: null, http: null,
  },
}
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
})
async function mount(element: ReactNode) {
  await act(() => root.render(element))
}

async function changeInput(input: HTMLInputElement, value: string) {
  await act(() => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value)
    input.dispatchEvent(new Event("input", { bubbles: true }))
  })
}

test("通知使用 Kumo 默认样式，标题与说明只出现一次", async () => {
  await mount(<Toasty toastManager={toasts}><div /></Toasty>)
  await act(() => notify("消息已受理", "可在消息记录中查看投递结果。"))
  const notices = document.querySelectorAll("[data-toast-title]")
  expect(notices).toHaveLength(1)
  expect(notices[0].textContent).toBe("消息已受理")
  expect(document.querySelector("[data-toast-description]")!.textContent).toBe("可在消息记录中查看投递结果。")
  expect(document.querySelector("[data-toast-icon]")).toBeNull()
})

test("网站名称预览和恢复默认仅变更待保存的内容", async () => {
  const site = { name: "测试站", logo: "data:image/png;base64,AA==" }
  await mount(
    <SiteContext.Provider value={{ site, error: "", saved: () => {} }}>
      <Brand />
      <SiteSettings />
    </SiteContext.Provider>,
  )
  const name = container.querySelector<HTMLInputElement>('input:not([type="file"])')!
  const preview = container.querySelector('[aria-label="网站标识预览"]')!
  const save = container.querySelector<HTMLButtonElement>('button[type="submit"]')!
  expect(save.disabled).toBe(true)
  await changeInput(name, "新站")
  expect(preview.textContent).toContain("新站")
  expect(save.disabled).toBe(false)
  const button = (text: string) => Array.from(container.querySelectorAll("button")).find((b) => b.textContent === text)!
  await act(() => button("恢复默认 Logo").click())
  expect(preview.querySelector("img")!.getAttribute("src")).toBe("/gateway.svg")
  expect(name.value).toBe("新站")
  await act(() => button("恢复默认").click())
  expect(name.value).toBe("Gateway")
  expect(container.firstElementChild!.textContent).toBe("测试站")
  expect(container.firstElementChild!.querySelector("img")!.getAttribute("src")).toBe(site.logo)
})

test("密钥输入默认遮挡，显示与隐藏不提交表单也不改变凭据", async () => {
  let submitted = false
  await mount(
    <form onSubmit={(e) => { e.preventDefault(); submitted = true }}>
      <SecretField label="管理令牌" required name="key" />
    </form>,
  )
  const form = container.querySelector("form")!
  const key = form.querySelector<HTMLInputElement>('input[name="key"]')!
  expect(key.validity.valueMissing).toBe(true)
  await changeInput(key, "test-credential")
  expect(key.type).toBe("password")
  await act(() => form.querySelector<HTMLButtonElement>('button[aria-label="显示管理令牌"]')!.click())
  expect(key.type).toBe("text")
  await act(() => form.querySelector<HTMLButtonElement>('button[aria-label="隐藏管理令牌"]')!.click())
  expect(key.type).toBe("password")
  expect(new FormData(form).get("key")).toBe("test-credential")
  expect(submitted).toBe(false)
})

test("同一个通道的两个群组成员可以分别排序和删除", async () => {
  function Rule() {
    const [members, set] = useState<Member[]>([{ id: 3, to: "first" }, { id: 3, to: "second" }])
    return <GroupFields members={members} channels={[channel]} onChange={set} />
  }
  await mount(<Rule />)
  const recipients = () => Array.from(container.querySelectorAll<HTMLInputElement>("input[aria-label$=接收人]"), (i) => i.value)
  const move = container.querySelector<HTMLButtonElement>('button[aria-label="上移 2 · 值班"]')!
  expect(recipients()).toEqual(["first", "second"])
  await act(() => move.click())
  expect(recipients()).toEqual(["second", "first"])
  const remove = container.querySelector<HTMLButtonElement>('button[aria-label="移除 2 · 值班"]')!
  await act(() => remove.click())
  expect(recipients()).toEqual(["second"])
})

test("编辑隐藏的 HTTP 凭据时保留方法、头名称和数字成功值", async () => {
  const http: Channel["config"]["http"] = { method: "PATCH", timeout_seconds: 5, auth: { kind: "bearer" }, headers: [{ name: "X-App" }] }
  const receipt = { path: "result.code", equals: 0, error_path: "/error/id" }
  const editing: Channel = { ...channel, kind: "webhook", config: { ...channel.config, http, receipt } }
  await mount(<form><ChannelFields kind="webhook" editing={editing} /></form>)
  const form = container.querySelector("form")!
  const next = channelValues(form, "webhook", [], true)
  expect(next.config.receipt).toEqual(receipt)
  expect(next.config.http).toEqual({
    ...http,
    auth: { kind: "bearer", token: "" },
    headers: [{ name: "X-App", value: "" }],
  })
  const panel = Array.from(form.querySelectorAll("button")).find((b) => b.textContent === "请求方法、认证和请求头")!
  await act(() => panel.click())
  await changeInput(form.querySelector<HTMLInputElement>('[name="httpBearer"]')!, "new-key")
  await changeInput(form.querySelector<HTMLInputElement>('[name="httpHeaderValue"]')!, "new-value")
  await act(() => panel.click())
  expect(panel.getAttribute("aria-expanded")).toBe("false")
  expect(channelValues(form, "webhook", [], true).config.http).toEqual({
    ...http,
    auth: { kind: "bearer", token: "new-key" },
    headers: [{ name: "X-App", value: "new-value" }],
  })
  await act(() => panel.click())
  const remove = container.querySelector<HTMLButtonElement>('button[aria-label="移除请求头 1"]')!
  await act(() => remove.click())
  expect(channelValues(form, "webhook", [], true).config.http?.headers).toEqual([])
  form.querySelector<HTMLInputElement>('[name="receiptValue"]')!.value = "{}"
  expect(() => channelValues(form, "webhook", [], true)).toThrow("成功值仅支持")
  for (const value of ["9007199254740993", "1e400"]) {
    form.querySelector<HTMLInputElement>('[name="receiptValue"]')!.value = value
    expect(() => channelValues(form, "webhook", [], true)).toThrow("超过可精确表示的数字范围")
  }
})

test("未配置自定义请求与业务回执时保持兼容", async () => {
  await mount(<form><ChannelFields kind="webhook" /></form>)
  const data = channelValues(container.querySelector("form")!, "webhook", [], true)
  expect(data.config.http).toBeNull()
  expect(data.config.receipt).toBeNull()
  expect(data.config.template).toBeNull()
})

test("通道、接收人、结束日期均进入筛选参数，按当地次日零点截止", async () => {
  const filters = { ...emptyFilters, channel: "3", start: "2026-03-07", end: "2026-03-08", recipient: "运维+1" }
  const result = new URLSearchParams()
  await mount(<HistoryFilters filters={filters} channels={[channel]} apply={(v) => appendFilters(result, v)} reset={() => {}} />)
  await act(() => container.querySelector("form")!.requestSubmit())
  expect(result.get("channel_id")).toBe("3")
  expect(result.get("recipient")).toBe("运维+1")
  expect(result.get("from")).toBe(String(new Date(2026, 2, 7).getTime() / 1000))
  expect(result.get("until")).toBe(String(new Date(2026, 2, 9).getTime() / 1000))
})

test("日期筛选保留单侧边界，清除后不再限制时间", () => {
  const day = "2026-12-31"
  const params = (start: string, end: string) => {
    const query = new URLSearchParams()
    appendFilters(query, { ...emptyFilters, start, end })
    return Object.fromEntries(query)
  }
  expect(params("", day)).toEqual({ until: String(new Date(2027, 0, 1).getTime() / 1000) })
  expect(params(day, "")).toEqual({ from: String(new Date(2026, 11, 31).getTime() / 1000) })
  expect(params("", "")).toEqual({})
})

test("推送趋势按各日的起始时间绘制，保留零值和未完成的投递", () => {
  const dates = [
    new Date("2026-03-08T00:00:00-08:00"),
    new Date("2026-03-09T00:00:00-07:00"),
    new Date("2026-03-10T00:00:00-07:00"),
  ]
  const stats = [
    { total: 8, success: 5, failed: 1 },
    { total: 0, success: 0, failed: 0 },
  ]
  const [first, second] = dates.map((d) => d.getTime())
  const series = trendSeries(dates, stats)
  expect(series).toMatchObject([
    { name: "推送总量", data: [[first, 8], [second, 0]] },
    { name: "成功", data: [[first, 5], [second, 0]] },
    { name: "失败", data: [[first, 1], [second, 0]] },
  ])
  expect(trendSeries(dates, stats, "failed")).toEqual([series[2]])
})

test("发件模板不保留草稿的路由、收件人或排队选项", () => {
  const draft = { content: "test", channels: ["secret"], to: "private", async: true }
  expect(messageFields(draft)).toEqual({ title: "", description: "", url: "", content: "test", render_mode: "raw" })
})

test.each(hookPresets)("$label 的已保存规则能找回示例", (item) => {
  const saved: Hook = {
    id: 1, name: item.label, channel_id: null, enabled: true, created_at: 0,
    fields: item.fields, template: item.template, unavailable_reason: null,
  }
  expect(sampleFor(saved)).toEqual(item.sample)
})

test("批次中尚有待投递项目时不标为成功", async () => {
  await mount(<BatchState counts={{ total: 3, failed: 0, success: 2 }} />)
  expect(container.textContent).toBe("投递中")
  await mount(<BatchState counts={{ total: 3, failed: 1, success: 2 }} />)
  expect(container.textContent).toBe("部分成功")
  await mount(<BatchState counts={{ total: 2, failed: 2, success: 0 }} />)
  expect(container.textContent).toBe("未确认成功")
})

const item: Message = {
  id: 1, channel_id: 3, channel: "值班", kind: "websocket", uuid: "batch", to: "",
  status: "failed", created_at: 1, completed_at: 2, duration_ms: 100, share_url: null,
  error: "设备未连接", failure_kind: "rejected", diagnostic: null,
  retry_uuid: null, retry_of: null, share_expires_at: null, ...messageFields({ content: "hello" }),
}

test("明确失败项可从重试确认返回选择，结果未知项不可选", async () => {
  await mount(
    <BatchDialog
      uuid={item.uuid} refresh={() => {}} open={() => {}} close={() => {}} inspect={() => {}}
      error="" loading={false}
      data={{
        uuid: item.uuid, items: [item, { ...item, id: 2, failure_kind: "unknown" }],
        retryable_ids: [1], removed: 0, removed_failed: 0,
      }}
    />,
  )
  const find = (label: string) => Array.from(document.querySelectorAll("button")).find((b) => b.textContent === label)
  expect(document.querySelector('[aria-label="重试目标 1"]')).toBeTruthy()
  expect(document.querySelector('[aria-label="重试目标 2"]')).toBeNull()
  await act(() => find("重试明确失败项 (1)")!.click())
  expect(find("确认重试")).toBeTruthy()
  await act(() => find("返回选择")!.click())
  expect(find("重试明确失败项 (1)")).toBeTruthy()
})

test("草稿请求未获回执时复用同一幂等键，确认或更改收件人后换新键", () => {
  const pending = new PendingSend()
  const input = { ...messageFields({ content: "hello" }), async: false, channels: ["值班"], to: "first" }
  expect(pending.keyFor(input, false)).toBeUndefined()
  const first = pending.keyFor(input, true)
  expect(first).toMatch(/^[a-f0-9]{32}$/)
  expect(pending.keyFor({ ...input }, true)).toBe(first)
  const next = pending.keyFor({ ...input, to: "second" }, true)
  expect(next).not.toBe(first)
  pending.clear()
  expect(pending.keyFor({ ...input, to: "second" }, true)).not.toBe(next)
  pending.clear()
  expect(pending.keyFor(input, false)).toBeUndefined()
})

test("分享时长清空后不能提交，只有明确填写 0 才长期有效", async () => {
  function Lifetime() {
    const [hours, setHours] = useState("72")
    return <form><ShareLifetime value={hours} change={setHours} description="时长" /></form>
  }
  await mount(<Lifetime />)
  const input = container.querySelector<HTMLInputElement>('[name="share_hours"]')!
  await changeInput(input, "")
  expect(input.value).toBe("")
  expect(input.validity.valueMissing).toBe(true)
  await changeInput(input, "0")
  expect(input.validity.valid).toBe(true)
  expect(new FormData(container.querySelector("form")!).get("share_hours")).toBe("0")
})

test("重新编辑带接收人的消息时显示接收人，停用记录时异步发送不可选", async () => {
  const draft = { ...messageFields({ content: "hello" }), channels: [channel.name], to: "guest" }
  await mount(<Composer draft={draft} channels={[channel]} persist={false} onClose={() => {}} onSent={() => {}} />)
  const form = document.querySelector<HTMLFormElement>("form#send")!
  const trigger = Array.from(form.querySelectorAll("button")).find((b) => b.textContent === "摘要、链接与接收人")!
  expect(trigger.getAttribute("aria-expanded")).toBe("true")
  const recipient = form.querySelector<HTMLInputElement>('input[value="guest"]')!
  expect(recipient.closest("[hidden]")).toBeNull()
  await act(() => trigger.click())
  expect(trigger.getAttribute("aria-expanded")).toBe("false")
  await act(() => trigger.click())
  expect(form.querySelector<HTMLInputElement>('input[value="guest"]')!.value).toBe("guest")
  expect(form.textContent).toContain("未保存记录，仅支持同步外发")
  const queued = form.querySelector('[role="switch"][aria-label="异步发送"]')!
  expect(queued.matches(':disabled, [aria-disabled="true"]')).toBe(true)
  expect(queued.getAttribute("aria-checked")).toBe("false")
})

test("草稿回执丢失后穿插发送模板，原草稿仍复用之前的键", () => {
  const pending = new PendingSend()
  const draft = { ...messageFields({ content: "draft" }), async: false, channels: ["值班"], to: "a" }
  const template = { ...draft, content: "template" }
  const first = pending.keyFor(draft, true)
  const other = pending.keyFor(template, true)
  expect(first).not.toBe(other)
  pending.complete(template)
  expect(pending.keyFor(draft, true)).toBe(first)
  expect(pending.keyFor(template, true)).not.toBe(other)
  pending.clear()
  expect(pending.keyFor(draft, true)).not.toBe(first)
})

test("排队时只能撤销原有分享，领取后可以生成新链接", async () => {
  const shared: Message = { ...item, status: "queued", share_url: "https://gateway.example.org/message/test" }
  await mount(<Sharing item={shared} defaultHours={10} refresh={() => {}} />)
  expect(container.textContent).toContain("撤销分享")
  expect(container.textContent).not.toContain("重新生成链接")
  await mount(<Sharing item={{ ...shared, status: "pending" }} defaultHours={10} refresh={() => {}} />)
  expect(container.textContent).toContain("重新生成链接")
})

test("导出备份时两次输入不同口令会停留在确认表单", async () => {
  await mount(<Backup refresh={() => {}} />)
  const exportButton = Array.from(container.querySelectorAll("button")).find((button) => button.textContent === "导出备份")
  await act(() => exportButton!.click())
  const form = document.querySelector<HTMLFormElement>("form#backup")!
  const inputs = form.querySelectorAll<HTMLInputElement>('input[type="password"]')
  expect(inputs).toHaveLength(2)
  await changeInput(inputs[0], "example-for-backup")
  await changeInput(inputs[1], "different-backup")
  await act(() => form.requestSubmit())
  expect(form.textContent).toContain("两次输入的口令不一致")
  expect(form.isConnected).toBe(true)
})

test("监控默认私有，只有启用公开并填写别名才会提交公开名称", async () => {
  const calls: RequestInit[] = []
  vi.stubGlobal("fetch", async (path: string, options: RequestInit) => {
    expect(path).toBe("/api/monitors")
    calls.push(options)
    return Response.json({ id: 1, key: null }, { status: 201 })
  })
  try {
    for (const publish of [false, true]) {
      const saved = vi.fn()
      await mount(<MonitorForm key={String(publish)} channels={[{ ...channel, is_default: true }]} saved={saved} close={() => {}} />)
      const form = document.querySelector<HTMLFormElement>("form#monitor")!
      const input = (name: string) => form.querySelector<HTMLInputElement>('input[name="' + name + '"]')!
      await changeInput(input("name"), "内部网站")
      await changeInput(input("target"), "https://example.com/health")
      expect(input("public_name")).toBeNull()
      if (publish) {
        const toggles = form.querySelectorAll<HTMLButtonElement>('[role="switch"]')
        await act(() => toggles[toggles.length - 1].click())
        await changeInput(input("public_name"), "主站")
      }
      await act(() => form.requestSubmit())
      expect(saved).toHaveBeenCalledWith(null)
      expect(JSON.parse(String(calls.at(-1)?.body))).not.toHaveProperty("revision")
      expect(JSON.parse(String(calls.at(-1)?.body))).toMatchObject({
        name: "内部网站", public_name: publish ? "主站" : "", target: "https://example.com/health",
        channel_id: null, failures: 3, recoveries: 2, interval: 60, timeout: 10, retry: 20,
      })
    }
  } finally {
    vi.unstubAllGlobals()
  }
})

test("监控编辑期间公开名称被撤下，修改宽限时间仍提交原版本并提示冲突", async () => {
  const fetch = vi.fn(async (_path: string, _options: RequestInit) =>
    Response.json({ message: "监控已更改，请刷新后重试" }, { status: 409 }),
  )
  vi.stubGlobal("fetch", fetch)
  const saved = vi.fn()
  const render = (revision: string, alias: string) => mount(
    <MonitorForm
      monitor={{ id: 2, config: { kind: "heartbeat", name: "任务", public_name: alias, revision } } as Monitor}
      channels={[{ ...channel, is_default: true }]}
      saved={saved}
      close={() => {}}
    />,
  )
  try {
    await render("before", "备份")
    const form = document.querySelector<HTMLFormElement>("form#monitor")!
    await changeInput(form.querySelector<HTMLInputElement>('[name="grace"]')!, "120")
    await render("after", "")
    await act(() => form.requestSubmit())
    expect(fetch).toHaveBeenCalledWith("/api/monitors/2", expect.objectContaining({ method: "PUT" }))
    expect(JSON.parse(String(fetch.mock.calls[0][1].body))).toMatchObject({
      revision: "before", grace: 120, public_name: "备份",
    })
    expect(form.textContent).toContain("监控已更改，请刷新后重试")
    expect(saved).not.toHaveBeenCalled()
  } finally {
    vi.unstubAllGlobals()
  }
})
