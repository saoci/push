import { useEffect, useState } from "react"
import { Button, Checkbox, Input, LayerDialog as Dialog, Select, Textarea } from "@cloudflare/kumo"
import { api, reason, UnconfirmedRequest, type Channel, type Draft, type Report, type Format } from "../api"
import { Alert, ChannelName } from "./Common"
import { MessageBody } from "./MessageBody"
import { formats, MessageTemplates, messageFields, type TemplateBody } from "./MessageTemplates"

interface Props {
  draft: Draft | null
  channels: Channel[]
  persist: boolean
  onClose: () => void
  onSent: (report: Report) => void
}
const empty: Draft = {
  channels: [],
  content: "",
  description: "",
  url: "",
  title: "",
  to: "",
  render_mode: "raw",
}

// One key per unacknowledged draft. Neither the content nor the key goes into browser storage.
export class PendingSend {
  private attempts = new Map<string, string>()

  keyFor(input: Draft & { async: boolean }, persist: boolean) {
    const body = JSON.stringify(input)
    const saved = this.attempts.get(body)
    if (saved) return saved
    if (!persist) return undefined
    const bytes = crypto.getRandomValues(new Uint8Array(16))
    const key = Array.from(bytes, (n) => n.toString(16).padStart(2, "0")).join("")
    this.attempts.set(body, key)
    return key
  }

  complete(input: Draft & { async: boolean }) {
    this.attempts.delete(JSON.stringify(input))
  }

  clear() {
    this.attempts.clear()
  }
}

export function Composer({ draft, channels, persist, onClose, onSent }: Props) {
  const [sending, setSending] = useState(false)
  const [pending] = useState(() => new PendingSend())
  const [expanded, expand] = useState(false)
  const [error, setError] = useState("")
  const [message, setMessage] = useState<Draft>(empty)
  const [preview, setPreview] = useState(false)
  const [queued, queue] = useState(false)
  const [templates, manage] = useState(false)
  const [previous, keep] = useState<TemplateBody>()
  useEffect(() => {
    pending.clear()
    if (draft) {
      setMessage(draft)
      expand(!!(draft.url || draft.to || draft.description))
      manage(false)
      keep(undefined)
      setPreview(false)
      queue(false)
      setError("")
    }
  }, [draft, pending])
  const selected = message.channels
  const available = channels.filter((c) => c.enabled)
  const destinations = available.filter((c) => selected.includes(c.name))
  const overrides = message.to ? message.to.split("|") : undefined
  const targets = destinations.flatMap((c) =>
    c.kind === "group"
      ? c.members.map((m, i) => ({ id: m.id, to: overrides?.[i] ?? m.to }))
      : [{ id: c.id, to: message.to }],
  )
  const count = new Set(targets.map((t) => t.id + ":" + t.to)).size
  // The server knows private default recipients and which templates use $to.
  const estimate = new Set(targets.map((t) => t.id)).size !== count &&
    targets.some(({ id, to }) =>
      !to || channels.some((c) => c.id === id && c.kind !== "websocket"),
    )
  function update(values: Partial<Draft>) {
    setMessage((m) => ({ ...m, ...values }))
  }
  function toggle(name: string, checked: boolean) {
    update({ channels: checked ? [...selected, name] : selected.filter((n) => n !== name) })
  }
  function applyTemplate(body: TemplateBody) {
    keep(messageFields(message))
    update(body)
    if (body.url || body.description || message.to) expand(true)
    manage(false)
    setPreview(false)
    setError("")
  }
  async function deliver(input: TemplateBody) {
    if (!input.content.trim() && !input.description.trim()) throw new Error("请输入正文或摘要")
    if ([...input.content, ...input.description].length > 12000)
      throw new Error("摘要和正文合计最多 12,000 个字符")
    if (!selected.length || selected.length > 16 || (count > 16 && !estimate))
      throw new Error("请选择 1 至 16 个通道，展开群组并去重后最多 16 个目标")
    if (overrides && destinations.some((c) => c.kind === "group" && c.members.length !== overrides.length))
      throw new Error("群组接收人需与成员顺序和数量对应，使用 | 分隔")
    if (targets.some((t) => !available.some((c) => c.id === t.id)))
      throw new Error("群组包含已停用或不可用的通道，请先检查群组成员")
    if (destinations.length !== selected.length)
      throw new Error("所选通道已更名或停用，请重新打开发送窗口")
    const payload = {
      ...messageFields(input),
      channels: selected,
      to: message.to,
      async: persist && queued,
    }
    const idempotencyKey = pending.keyFor(payload, persist)
    try {
      const report = await api<Report>("send", "POST", payload, { idempotencyKey })
      pending.complete(payload)
      onSent(report)
      return report
    } catch (e) {
      if (!(e instanceof UnconfirmedRequest)) throw e
      const hint = idempotencyKey
        ? "请先查看消息记录。幂等键有效期内，在本窗口保持内容和目标不变重发会复用原请求。"
        : "未保存消息记录，请先核对接收情况再决定是否重发。"
      throw new Error("暂时无法确认投递结果。" + hint)
    }
  }
  async function submit() {
    if (sending) return
    setSending(true)
    setError("")
    try {
      await deliver(message)
      onClose()
    } catch (e) {
      setError(reason(e))
    } finally {
      setSending(false)
    }
  }
  return (
    <Dialog.Root
      open={!!draft}
      onOpenChange={(open) => {
        if (!open) onClose()
      }}
      dismissDisabled={sending}
    >
      <Dialog.Content closeLabel="关闭">
        <Dialog.Title>{templates ? "消息模板" : "发送消息"}</Dialog.Title>
        <Dialog.Body>
          {templates ? (
            <MessageTemplates
              draft={message}
              queued={persist && queued}
              busy={sending}
              lock={setSending}
              apply={applyTemplate}
              send={deliver}
            />
          ) : (
            <form
              id="send"
              className="fields"
              onSubmit={(e) => {
                e.preventDefault()
                void submit()
              }}
            >
              <fieldset>
                <legend>推送通道</legend>
                <div className="choices">
                  {available.map((ch) => (
                    <Checkbox
                      key={ch.id}
                      controlFirst
                      checked={selected.includes(ch.name)}
                      onCheckedChange={(v) => toggle(ch.name, v)}
                      label={<ChannelName kind={ch.kind} name={ch.name} />}
                    />
                  ))}
                </div>
              </fieldset>
              <Input
                label="消息标题（选填）"
                maxLength={200}
                value={message.title}
                onChange={(e) => update({ title: e.target.value })}
                placeholder="例如，生产环境部署完成"
              />
              <div className="inline-item wrap-items between">
                <Select<Format>
                  label="正文格式"
                  items={formats}
                  value={message.render_mode}
                  onValueChange={(v) => v && update({ render_mode: v })}
                />
                <div className="inline-item wrap-items">
                  <Button type="button" disabled={sending} onClick={() => manage(true)}>
                    消息模板
                  </Button>
                  <Button
                    type="button"
                    onClick={() => setPreview(!preview)}
                    disabled={!preview && !message.content.trim() && !message.description.trim()}
                  >
                    {preview ? "继续编辑" : "预览"}
                  </Button>
                </div>
              </div>
              {previous && (
                <div className="inline-item wrap-items">
                  <span className="muted">已套用模板，目标保持不变。</span>
                  <Button
                    type="button"
                    variant="ghost"
                    disabled={sending}
                    onClick={() => {
                      update(previous)
                      if (previous.url || previous.description || message.to) expand(true)
                      keep(undefined)
                      setPreview(false)
                      setError("")
                    }}
                  >
                    恢复原草稿
                  </Button>
                </div>
              )}
              {preview ? (
                <MessageBody message={message} />
              ) : (
                <Textarea
                  required={!message.description.trim()}
                  label="消息内容"
                  value={message.content}
                  maxLength={12000}
                  rows={5}
                  placeholder="输入要推送的内容"
                  onChange={(e) => update({ content: e.target.value })}
                />
              )}
              <details
                className="extra"
                key={draft?.channels.join() ?? "empty"}
                open={expanded}
                onToggle={(e) => expand(e.currentTarget.open)}
              >
                <summary>摘要、链接与接收人</summary>
                <div className="fields">
                  <Input
                    label="摘要"
                    maxLength={12000}
                    value={message.description}
                    onChange={(e) => update({ description: e.target.value })}
                  />
                  <Input
                    label="消息链接"
                    type="url"
                    placeholder="https://"
                    value={message.url}
                    onChange={(e) => update({ url: e.target.value })}
                  />
                  <Input
                    label="指定接收人"
                    value={message.to}
                    onChange={(e) => update({ to: e.target.value })}
                    placeholder="留空使用通道默认值"
                    description="群组按成员顺序用 | 分隔。能否指定接收人取决于通道类型。"
                  />
                </div>
              </details>
              <Checkbox
                label="异步发送"
                disabled={!persist}
                checked={persist && queued}
                onCheckedChange={queue}
              />
              {!persist && <p className="muted">未保存记录，仅支持同步外发。</p>}
              {persist && queued && (
                <p className="muted">
                  加入队列后即可关闭窗口，投递结果见「消息记录」。需要开启记录保存。
                </p>
              )}
              <Alert text={error} />
            </form>
          )}
        </Dialog.Body>
        <Dialog.Actions dismissLabel={templates ? "关闭" : "取消"}>
          {templates ? (
            <Dialog.Action type="button" disabled={sending} onClick={() => {
              if (message.to || message.url || message.description) expand(true)
              manage(false)
            }}>
              返回草稿
            </Dialog.Action>
          ) : (
            <Dialog.Action form="send" type="submit" loading={sending} disabled={!count}>
              {persist && queued ? "加入队列" : (estimate ? "最多发送到 " : "发送到 ") + count + " 个目标"}
            </Dialog.Action>
          )}
        </Dialog.Actions>
      </Dialog.Content>
    </Dialog.Root>
  )
}
