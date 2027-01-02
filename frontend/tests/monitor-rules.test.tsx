import { act } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, expect, test, vi } from "vitest"
import type { MonitorConfig } from "../src/monitors"
import { MonitorDetails } from "../src/components/MonitorDetails"
import { monitorRules, NotificationTemplate, ResponseRules, ScheduleRules } from "../src/components/MonitorRules"

Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })
let root: Root
let form: HTMLFormElement

beforeEach(() => {
  form = document.createElement("form")
  document.body.append(form)
  root = createRoot(form)
})

afterEach(async () => {
  await act(() => root.unmount())
  form.remove()
  vi.unstubAllGlobals()
})

test("折叠的响应规则、通知模板和本地维护时间完整保留", async () => {
  const start = new Date(2040, 1, 8, 14, 23, 37).getTime() / 1000
  const rules = {
    assertion: { kind: "json", path: "data.ready", equals: false },
    maintenance: { start, end: start + 7200 },
    mute_until: start + 1800,
    cert_days: 14,
    alert_title: "$name $event",
    alert_content: "$reason\n$time $$",
  } as const
  const config: MonitorConfig = {
    ...rules, name: "站点", target: "https://example.com", kind: "http", public_name: "",
    interval: 60, failures: 3, recoveries: 2, recovery: true, retry: 20, grace: 0,
    repeat: 0, timeout: 10, channel_id: null,
  }
  await act(() => root.render(
    <>
      <input name="target" defaultValue={config.target} />
      <ResponseRules config={config} />
      <ScheduleRules config={config} />
      <NotificationTemplate name={config.name} config={config} />
    </>,
  ))
  expect(monitorRules(new FormData(form))).toEqual(rules)
  const startField = form.querySelector<HTMLInputElement>('[name="maintenance_start"]')!
  expect(startField.value).toMatch(/^2040-02-08T14:23:37(?:\.000)?$/)
  startField.value = ""
  expect(() => monitorRules(new FormData(form))).toThrow("维护")
})

test("关键词保留排除条件和原文，JSON 期望值按类型与 UTF-8 字节数校验", () => {
  const fields = new FormData()
  fields.set("assertion", "excludes")
  fields.set("keyword", " 已下线 ")
  expect(monitorRules(fields).assertion).toEqual({ kind: "keyword", text: " 已下线 ", negate: true })
  fields.set("keyword", "中".repeat(513))
  expect(() => monitorRules(fields)).toThrow("512")
  fields.set("assertion", "json")
  fields.set("path", "a.b")
  for (const equals of [false, 0, "0", "中".repeat(42)]) {
    fields.set("equals", JSON.stringify(equals))
    expect(monitorRules(fields).assertion).toEqual({ kind: "json", path: "a.b", equals })
  }
  for (const invalid of ["null", "[]", "{}", "1e900", JSON.stringify("中".repeat(43))]) {
    fields.set("equals", invalid)
    expect(() => monitorRules(fields)).toThrow("期望")
  }
})

test("模板预览只提交示例和纯文本字段，修改后清除旧结果", async () => {
  const fetch = vi.fn(async (_path: string, _options: RequestInit) => Response.json({ title: "故障", content: "示例 <b>通知</b>" }))
  vi.stubGlobal("fetch", fetch)
  await act(() => root.render(<NotificationTemplate name="站点" />))
  const button = [...form.querySelectorAll("button")].find((b) => b.textContent === "预览通知")!
  await act(() => button.click())
  expect(fetch).toHaveBeenCalledOnce()
  expect(fetch.mock.calls[0][0]).toBe("/api/monitors/preview")
  expect(JSON.parse(String(fetch.mock.calls[0][1].body))).toEqual({
    name: "站点", kind: "down", alert_title: "", alert_content: "",
  })
  expect(form.querySelector(".monitor-preview")?.textContent).toContain("<b>通知</b>")
  await act(() => root.render(<NotificationTemplate name="新服务" />))
  expect(form.querySelector(".monitor-preview")).toBeNull()
})

test("维护中禁止手动探测，取消静默只变更静默期限", async () => {
  const now = Math.floor(Date.now() / 1000)
  const fetch = vi.fn(async (_path: string, options: RequestInit) => {
    if (options.method === "PUT") return new Response(null, { status: 204 })
    return Response.json({
      config: {
        name: "主站", kind: "http", target: "https://example.com", public_name: "", channel_id: null, interval: 60,
        mute_until: now + 3600, maintenance: { start: now - 60, end: now + 300 }, cert_days: 7,
      },
      state: { status: "maintenance", since: now - 60, ms: 12, cert_expires_at: now + 86400 },
      day: [1, 1], week: [1, 1], month: [1, 1], days: [], checks: [], incidents: [],
      alerts: [{ kind: "certificate", at: now, status: "success" }, { kind: "down", at: now, status: "muted" }],
    })
  })
  vi.stubGlobal("fetch", fetch)
  const refresh = vi.fn()
  await act(() => root.render(
    <MonitorDetails id={3} channels={[]} revision={0} close={vi.fn()} edit={vi.fn()} reveal={vi.fn()} refresh={refresh} />,
  ))
  const button = (label: string) => [...form.querySelectorAll("button")].find((b) => b.textContent === label)!
  expect(button("立即检测").disabled).toBe(true)
  expect(form.textContent).toContain("维护结束")
  expect(form.textContent).toContain("证书有效期至")
  expect(form.textContent).toContain("证书到期提醒")
  expect(form.textContent).toContain("告警已静默至")
  await act(() => button("取消静默").click())
  expect(fetch).toHaveBeenLastCalledWith("/api/monitors/3/mute", expect.objectContaining({
    method: "PUT", body: JSON.stringify({ until: 0 }),
  }))
  expect(refresh).toHaveBeenCalledOnce()
})
