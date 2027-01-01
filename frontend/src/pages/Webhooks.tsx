import { useRef, useState } from "react"
import {
  Badge,
  Button,
  Checkbox,
  Input,
  LayerCard,
  LayerDialog as Dialog,
  Select,
  Textarea,
} from "@cloudflare/kumo"
import { ArrowsClockwise, PencilSimple, Plus, Trash, WebhooksLogo } from "@phosphor-icons/react"
import { api, useRemote, reason, type Channel, type Hook, type Content } from "../api"
import { Alert, ChannelName } from "../components/Common"
import { MessageBody } from "../components/MessageBody"
import { PanelLoading } from "../components/Loading"
import { OneTimeKey } from "../components/Secrets"

const pretty = (data: unknown) => JSON.stringify(data, null, 2)
type Props = { channels: Channel[]; revision: number; refresh: () => void }
type Operation = { hook: Hook; kind: "delete" | "rotate" }

export default function Webhooks({ channels, revision, refresh }: Props) {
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

  const [preview, showPreview] = useState<Content>()
  const [testing, setTesting] = useState(false)
  const edits = useRef(0)

  function start(hook?: Hook) {
    showPreview(undefined)
    select(String(hook?.channel_id ?? channels.find((c) => c.is_default)?.id ?? ""))
    enable(hook?.enabled ?? true)
    edit(hook)
    reset((v) => v + 1)
    setError("")
    display(true)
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
      channel_id: Number(channel),
      fields: parse("fields"),
      template: parse("template"),
    }
    if (Object.values(payload.fields).some((s) => typeof s !== "string"))
      throw new Error("提取路径必须为字符串")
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
    if (testing) return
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
  const name = (id: number) => channels.find((c) => c.id === id)?.name ?? ""
  const items =
    data?.filter((h) =>
      (h.name + " " + name(h.channel_id)).toLowerCase().includes(search.trim().toLowerCase()),
    ) ?? []
  const rotate = action?.kind === "rotate"
  if (!data && loading) return <PanelLoading label="正在加载 Webhook" />
  return (
    <>
      <Alert text={error || (!action && !open ? problem : "")} />
      <LayerCard>
        <LayerCard.Secondary className="panel-head wrap-items">
          <h2>接收外部事件</h2>
          <Button disabled={!channels.length} icon={Plus} onClick={() => start()}>
            添加 Webhook
          </Button>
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
            <div className="empty">
              <WebhooksLogo size={28} />
              {search ? "没有匹配的接口" : "接收 JSON 事件，提取字段并转发到指定通道或群组。"}
            </div>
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
        每个接口绑定一个目标，地址中的密钥只显示一次。需要向外发送自定义 JSON 时，请在「推送通道」中添加
        Webhook。
      </p>
      <Dialog.Root open={open} onOpenChange={display} dismissDisabled={busy || testing}>
        <Dialog.Content size="lg" closeLabel="关闭">
          <Dialog.Title>{current ? "编辑" : "添加"} Webhook</Dialog.Title>
          <Dialog.Body>
            <form
              key={version}
              id="hook"
              onInput={() => {
                edits.current++
                showPreview(undefined)
                setError("")
              }}
              className="fields"
              onSubmit={(e) => {
                e.preventDefault()
                save(e.currentTarget)
              }}
            >
              <Input
                name="name"
                label="接口名称"
                placeholder="例如，版本发布"
                required
                maxLength={48}
                defaultValue={current?.name}
              />
              <Select<string>
                label="目标通道"
                value={channel}
                items={channels.map((c) => ({
                  value: String(c.id),
                  label: <ChannelName kind={c.kind} name={c.name + (c.enabled ? "" : "（已停用）")} />,
                }))}
                onValueChange={(v) => v && select(v)}
              />
              <Textarea
                label="字段提取"
                required
                name="fields"
                rows={4}
                description="支持点分路径、数组下标和 JSON Pointer。alerts.# 取长度，alerts.#.status 提取各项状态。"
                defaultValue={pretty(
                  current?.fields ?? { name: "repository.name", version: "release.tag_name" },
                )}
              />
              <Textarea
                label="消息模板"
                required
                name="template"
                rows={5}
                description="使用 $变量名 引用提取值，支持 title、description、content、url、render_mode、async。"
                defaultValue={pretty(
                  current?.template ?? { title: "$name 发布新版本", content: "版本号 $version" },
                )}
              />
              <details className="extra">
                <summary>用示例 JSON 预览消息</summary>
                <div className="fields">
                  <Textarea
                    label="示例事件"
                    name="sample"
                    rows={5}
                    defaultValue={pretty({ repository: { name: "Push" }, release: { tag_name: "v1.2.0" } })}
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
              </details>
              <Checkbox label="启用接口" checked={enabled} onCheckedChange={enable} />
              <Alert text={problem} />
            </form>
          </Dialog.Body>
          <Dialog.Actions dismissLabel="取消">
            <Dialog.Action type="submit" form="hook" disabled={testing} loading={busy}>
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
