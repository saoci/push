import { act, useState, type ReactNode } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, expect, test } from "vitest"
import type { Channel, Hook, Member, Message } from "../src/api"
import { GroupFields, ChannelFields, channelValues } from "../src/components/ChannelFields"
import { HistoryFilters, appendFilters, emptyFilters } from "../src/components/HistoryFilters"
import { messageFields } from "../src/components/MessageTemplates"
import { Composer, PendingSend } from "../src/components/Composer"
import { ShareLifetime, Sharing } from "../src/components/Sharing"
import { Backup } from "../src/components/Backup"
import { BatchDialog, BatchState } from "../src/components/BatchDetails"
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
  expect(form.querySelector("details")!.open).toBe(true)
  expect(form.querySelector('input[value="guest"]')).toBeTruthy()
  expect(form.textContent).toContain("未保存记录，仅支持同步外发")
  expect(form.querySelectorAll('input[type="checkbox"]:disabled')).toHaveLength(1)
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
  const shared: Message = { ...item, status: "queued", share_url: "https://push.example.org/message/test" }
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
