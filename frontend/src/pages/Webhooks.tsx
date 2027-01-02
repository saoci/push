import { AddPageAction } from "../components/PageControls"
import { useRef, useState } from "react"
import {
  Badge,
  Button,
  Banner,
  Empty,
  Switch,
  Input,
  LayerCard,
  LayerDialog as Dialog,
  Select,
  Textarea,
} from "@cloudflare/kumo"
import { ArrowsClockwise, PencilSimple, Trash, WebhooksLogo } from "@phosphor-icons/react"
import { api, needsInbox, useRemote, reason, type Channel, type Hook, type Content } from "../api"
import { Disclosure, Alert, ChannelName } from "../components/Common"
import { MessageBody } from "../components/MessageBody"
import { PageLoading } from "../components/PageLoading"
import { OneTimeKey } from "../components/Secrets"
import { hookPresets, sampleFor, type HookPreset } from "./hookPresets"

const pretty = (data: unknown) => JSON.stringify(data, null, 2)
type Props = { channels: Channel[]; persist: boolean; revision: number; refresh: () => void }
type Operation = { hook: Hook; kind: "delete" | "rotate" }

export default function Webhooks({ channels, persist, revision, refresh }: Props) {
  const { data, error, loading } = useRemote<Hook[]>("webhooks", revision)
  const [current, edit] = useState<Hook>()
  const [open, display] = useState(false)
  const [busy, loadingAction] = useState(false)
  const [problem, setError] = useState("")
  const [search, find] = useState("")
  const [action, ask] = useState<Operation>()
  const [enabled, enable] = useState(true)
  const [channel, select] = useState("")
  const [key, reveal] = useState("")
  const [version, reset] = useState(0)
  const [title, setTitle] = useState("")
  const [preset, choose] = useState<HookPreset>()
  const [replacement, propose] = useState<HookPreset>()
  const [modified, markModified] = useState(false)

  const [preview, showPreview] = useState<Content>()
  const [testing, setTesting] = useState(false)
  const edits = useRef(0)

  function invalidate() {
    edits.current++
    showPreview(undefined)
    setError("")
  }
  function suggested(label: string) {
    let title = label
    let suffix = 2
    while (data?.some((entry) => entry.name === title)) title = label + " " + suffix++
    return title
  }
  function start(hook?: Hook) {
    invalidate()
    select(String(hook?.channel_id ?? "default"))
    setTitle(hook?.name ?? suggested(hookPresets[0].label))
    choose(hook ? undefined : hookPresets[0])
    propose(undefined)
    markModified(!!hook)
    enable(hook?.enabled ?? true)
    edit(hook)
    reset((v) => v + 1)
    display(true)
  }
  function apply(next: HookPreset) {
    if (!current && (!title || (preset && title === suggested(preset.label)))) setTitle(suggested(next.label))
    choose(next)
    markModified(false)
    propose(undefined)
    reset((v) => v + 1)
    invalidate()
  }
  async function run(task: () => Promise<void>) {
    if (busy) return
    loadingAction(true)
    setError("")
    try {
      await task()
      display(false)
      ask(undefined)
      refresh()
    } catch (e) {
      setError(reason(e))
    } finally {
      loadingAction(false)
    }
  }
  function values(form: HTMLFormElement) {
    const fields = new FormData(form)
    const value = (k: string) => String(fields.get(k) ?? "").trim()
    function parse(k: string) {
      try {
        const obj = JSON.parse(value(k))
        if (!obj || typeof obj !== "object" || Array.isArray(obj)) throw new Error()
        return obj
      } catch {
        throw new Error((k === "fields" ? "字段提取" : "消息模板") + "需要合法的 JSON 对象")
      }
    }
    const payload = {
      name: value("name"),
      enabled,
      channel_id: channel === "default" ? null : Number(channel),
      fields: parse("fields"),
      template: parse("template"),
    }
    for (const field of Object.values(payload.fields)) {
      if (typeof field === "string") continue
      if (!field || typeof field !== "object" || Array.isArray(field) ||
          !("path" in field) || typeof field.path !== "string" ||
          Object.entries(field).some(([key, v]) =>
            key === "optional" || key === "literal" ? typeof v !== "boolean" :
            !["default", "path", "join"].includes(key) || typeof v !== "string"
          ))
        throw new Error("提取规则应为路径字符串或包含 path 的对象，可选 optional、literal、default 和 join")
    }
    return payload
  }
  async function test(form: HTMLFormElement) {
    if (testing || busy) return
    setTesting(true)
    setError("")
    showPreview(undefined)
    const request = edits.current
    try {
      const hook = values(form)
      if (!hook.name) hook.name = "预览"
      const raw = String(new FormData(form).get("sample") ?? "")
      const payload = JSON.parse(raw)
      const result = await api<{ message: Content }>("webhooks/preview", "POST", { hook, payload })
      if (request === edits.current) showPreview(result.message)
    } catch (e) {
      if (request === edits.current)
        setError(e instanceof SyntaxError ? "请填写有效的 JSON 示例" : reason(e))
    } finally {
      setTesting(false)
    }
  }
  function save(form: HTMLFormElement) {
    if (testing || replacement) return
    void run(async () => {
      const payload = values(form)
      if (current) await api("webhooks/" + current.id, "PUT", payload)
      else reveal((await api<{ key: string }>("webhooks", "POST", payload)).key)
    })
  }
  function confirm() {
    if (!action) return
    const path = "webhooks/" + action.hook.id
    void run(async () => {
      if (action.kind === "delete") await api(path, "DELETE")
      else reveal((await api<{ key: string }>(path + "/rotate", "POST")).key)
    })
  }
  function issue(c: Channel) {
    if (!c.enabled) return "已停用"
    if (c.members.some((m) => !channels.find((v) => v.id === m.id)?.enabled)) return "成员已停用"
    if (!persist && needsInbox(c, channels)) return "需开启记录"
    return ""
  }
  const defaultChannel = channels.find((c) => c.is_default)
  const name = (id: number | null) =>
    id === null
      ? "跟随默认通道（" + (defaultChannel?.name ?? "未设置") + "）"
      : channels.find((c) => c.id === id)?.name ?? "通道不可用"
  const items =
    data?.filter((h) =>
      (h.name + " " + name(h.channel_id)).toLowerCase().includes(search.trim().toLowerCase()),
    ) ?? []
  const rotate = action?.kind === "rotate"
  if (!data && loading) return <PageLoading section="#webhooks" label="正在加载 Webhook" />
  return (
    <>
      <AddPageAction section="#webhooks" add={channels.length ? () => start() : undefined} />
      <Alert text={error || (!action && !open ? problem : "")} />
      <LayerCard>
        <LayerCard.Secondary className="panel-head wrap-items">
          <h2>接收外部事件</h2>
        </LayerCard.Secondary>
        <LayerCard.Primary className="flush">
          {data && data.length > 0 && (
            <div className="hook-filter">
              <Input
                aria-label="搜索 Webhook"
                type="search"
                placeholder="搜索接口或通道"
                value={search}
                onChange={(e) => find(e.target.value)}
              />
            </div>
          )}
          {items.length === 0 && (
            <Empty
              className="panel-empty"
              size="sm"
              icon={<WebhooksLogo size={28} />}
              title={search ? "没有匹配的接口" : "暂无 Webhook"}
              description={search ? undefined : "接收 JSON 事件，提取字段并转发到指定通道或群组。"}
            />
          )}
          {items.map((h) => (
            <div key={h.id} className="channel-row">
              <div className="channel-info">
                <WebhooksLogo size={24} color="#b22651" />
                <div>
                  <div className="inline-item wrap-items">
                    <strong>{h.name}</strong>
                    <Badge variant={h.enabled ? "success" : "secondary"}>
                      {h.enabled ? "已启用" : "已停用"}
                    </Badge>
                  </div>
                  <p className="muted">POST JSON → {name(h.channel_id)}</p>
                  {h.enabled && h.unavailable_reason && <Alert text={h.unavailable_reason} />}
                </div>
              </div>
              <div className="actions">
                <Button icon={PencilSimple} onClick={() => start(h)}>
                  编辑
                </Button>
                <Button
                  title="重置接口地址"
                  aria-label={"重置 " + h.name + " 的接口地址"}
                  icon={ArrowsClockwise}
                  variant="ghost"
                  shape="square"
                  onClick={() => ask({ kind: "rotate", hook: h })}
                />
                <Button
                  title="删除"
                  aria-label={"删除 " + h.name}
                  icon={Trash}
                  variant="ghost"
                  shape="square"
                  onClick={() => ask({ kind: "delete", hook: h })}
                />
              </div>
            </div>
          ))}
        </LayerCard.Primary>
      </LayerCard>
      <p className="muted">
        接口可跟随默认通道或固定到指定通道或群组。密钥只显示一次。需要向外发送自定义 JSON 时，请在「通知通道」中添加
        Webhook。
      </p>
      <Dialog.Root open={open} onOpenChange={display} dismissDisabled={busy || testing}>
        <Dialog.Content size="lg" closeLabel="关闭">
          <Dialog.Title>{current ? "编辑" : "添加"} Webhook</Dialog.Title>
          <Dialog.Body>
            <form
              key={version}
              id="hook"
              onInput={(event) => {
                if (event.target instanceof HTMLTextAreaElement) markModified(true)
                invalidate()
              }}
              className="fields"
              onSubmit={(e) => {
                e.preventDefault()
                save(e.currentTarget)
              }}
            >
              <Select<string>
                label="事件预设"
                disabled={busy || testing}
                value={modified ? "custom" : preset?.label ?? "custom"}
                items={{
                  custom: { label: "自定义规则", disabled: true },
                  ...Object.fromEntries(hookPresets.map((item) => [item.label, item.label])),
                }}
                onValueChange={(value) => {
                  const item = hookPresets.find((p) => p.label === value)
                  if (!item) return
                  if (modified) propose(item)
                  else apply(item)
                }}
              />
              {replacement && (
                <Banner
                  variant="alert"
                  role="alert"
                  description={
                    <div className="inline-item wrap-items">
                      <span>套用「{replacement.label}」将替换字段提取、消息模板和示例事件。</span>
                      <Button onClick={() => apply(replacement)}>套用预设</Button>
                      <Button variant="ghost" onClick={() => propose(undefined)}>保留原内容</Button>
                    </div>
                  }
                />
              )}
              <Input
                name="name"
                label="接口名称"
                placeholder="例如，版本发布"
                required
                maxLength={48}
                value={title}
                onChange={(e) => setTitle(e.target.value)}
              />
              <Select<string>
                label="目标通道"
                value={channel}
                items={{
                  default: { label: name(null), disabled: !defaultChannel || !!issue(defaultChannel) },
                  ...Object.fromEntries(channels.map((c) => [
                    String(c.id),
                    {
                      label: <ChannelName kind={c.kind} name={c.name + (issue(c) ? "（" + issue(c) + "）" : "")} />,
                      disabled: !!issue(c),
                    },
                  ])),
                }}
                onValueChange={(v) => {
                  if (!v) return
                  select(v)
                  invalidate()
                }}
              />
              <Textarea
                label="字段提取"
                required
                name="fields"
                rows={4}
                description="支持点分路径、数组下标和 JSON Pointer。alerts.# 取长度，alerts.#.status 提取各项状态。"
                defaultValue={pretty(preset?.fields ?? current?.fields)}
              />
              <Disclosure title="条件筛选和可选字段示例">
                <div className="fields">
                  <p><code>alerts.#(status=="firing").name</code> 取首个匹配名称。条件后再加一个 # 则取所有匹配项。</p>
                  <p><code>alerts.#(name%"api-*")#.name</code> 用 * 匹配任意长度，? 匹配单个字符。</p>
                  <p><code>{JSON.stringify({ path: "alerts.#.name", join: "、" })}</code> 可把数组合并为一行。</p>
                  <p><code>{JSON.stringify({ path: "owner", default: "未分配" })}</code> 为缺失字段设置默认值，使用 <code>optional</code> 并设为 true 则留空。</p>
                </div>
              </Disclosure>
              <Textarea
                label="消息模板"
                required
                name="template"
                rows={5}
                description="使用 $变量名 引用提取值，支持 title、description、content、url、render_mode、async。"
                defaultValue={pretty(preset?.template ?? current?.template)}
              />
              {!persist && <p className="muted">未开启消息记录。请选择外部通道，模板中不要启用异步发送。</p>}
              <Disclosure title="用示例 JSON 预览消息" keepMounted>
                <div className="fields">
                  <Textarea
                    label="示例事件"
                    name="sample"
                    rows={5}
                    defaultValue={pretty(preset?.sample ?? sampleFor(current))}
                    description="仅预览转换结果，不会保存事件或发送消息。"
                  />
                  <div>
                    <Button
                      type="button"
                      disabled={busy}
                      loading={testing}
                      onClick={(e) => e.currentTarget.form && void test(e.currentTarget.form)}
                    >
                      预览消息
                    </Button>
                  </div>
                  {preview && <MessageBody message={preview} />}
                </div>
              </Disclosure>
              <Switch label="启用接口" checked={enabled} onCheckedChange={enable} />
              <Alert text={problem} />
            </form>
          </Dialog.Body>
          <Dialog.Actions dismissLabel="取消">
            <Dialog.Action type="submit" form="hook" disabled={testing || !!replacement} loading={busy}>
              {current ? "保存" : "创建接口"}
            </Dialog.Action>
          </Dialog.Actions>
        </Dialog.Content>
      </Dialog.Root>
      <Dialog.Alert
        open={!!action}
        onOpenChange={(v) => {
          if (!v) {
            ask(undefined)
            setError("")
          }
        }}
        dismissDisabled={busy}
      >
        <Dialog.Content size="sm" closeLabel="关闭">
          <Dialog.Title>{rotate ? "重置接口地址" : "删除 Webhook"}</Dialog.Title>
          <Dialog.Body>
            <p>
              「{action?.hook.name}」的原地址将立即失效。
              {rotate ? "请及时更新调用方配置。" : "删除后无法恢复。"}
            </p>
            <Alert text={problem} />
          </Dialog.Body>
          <Dialog.Actions dismissLabel="取消">
            <Dialog.Action variant="destructive" onClick={confirm} loading={busy}>
              {rotate ? "重置" : "删除"}
            </Dialog.Action>
          </Dialog.Actions>
        </Dialog.Content>
      </Dialog.Alert>
      <OneTimeKey
        label="接口地址"
        value={key ? location.origin + "/webhook/" + key : ""}
        close={() => reveal("")}
      />
    </>
  )
}
