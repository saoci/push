import { useEffect, useState } from "react"
import { Button, Checkbox, Input, LayerDialog as Dialog, Select, Textarea } from "@cloudflare/kumo"
import { api, reason, type Channel, type Draft, type Report, type Format } from "../api"
import { Alert, ChannelName } from "./Common"
import { MessageBody } from "./MessageBody"

interface Props {
  draft: Draft | null
  channels: Channel[]
  persist: boolean
  onClose: () => void
  onSent: (report: Report) => void
}
const formats = { raw: "纯文本", markdown: "Markdown", code: "代码" }
const empty: Draft = {
  channels: [],
  content: "",
  description: "",
  url: "",
  title: "",
  to: "",
  render_mode: "raw",
}

export function Composer({ draft, channels, persist, onClose, onSent }: Props) {
  const [sending, setSending] = useState(false)
  const [error, setError] = useState("")
  const [message, setMessage] = useState<Draft>(empty)
  const [preview, setPreview] = useState(false)
  const [queued, queue] = useState(false)
  useEffect(() => {
    if (draft) {
      setMessage(draft)
      setPreview(false)
      queue(false)
      setError("")
    }
  }, [draft])
  const selected = message.channels
  const available = channels.filter((c) => c.enabled)
  const destinations = available.filter((c) => selected.includes(c.name))
  const count = new Set(
    destinations.flatMap((c) => (c.kind === "group" ? c.members.map((m) => m.id) : [c.id])),
  ).size
  function update(values: Partial<Draft>) {
    setMessage((m) => ({ ...m, ...values }))
  }
  function toggle(name: string, checked: boolean) {
    update({ channels: checked ? [...selected, name] : selected.filter((n) => n !== name) })
  }
  async function submit() {
    if (sending) return
    if (!message.content.trim() && !message.description.trim()) return setError("请输入正文或摘要")
    if ([...message.content, ...message.description].length > 12000)
      return setError("摘要和正文合计最多 12,000 个字符")
    if (!selected.length || selected.length > 16 || count > 16)
      return setError("请选择 1 至 16 个通道，群组按成员数计算")
    if (destinations.length !== selected.length)
      return setError("所选通道已更名或停用，请重新打开发送窗口")
    setSending(true)
    setError("")
    try {
      const report = await api<Report>("send", "POST", { ...message, async: persist && queued })
      onSent(report)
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
        <Dialog.Title>发送消息</Dialog.Title>
        <Dialog.Body>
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
              <Button
                type="button"
                onClick={() => setPreview(!preview)}
                disabled={!preview && !message.content.trim() && !message.description.trim()}
              >
                {preview ? "继续编辑" : "预览"}
              </Button>
            </div>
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
              open={!!(draft?.url || draft?.to || draft?.description)}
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
        </Dialog.Body>
        <Dialog.Actions dismissLabel="取消">
          <Dialog.Action form="send" type="submit" loading={sending} disabled={!count}>
            {persist && queued ? "加入队列" : "发送到 " + count + " 个通道"}
          </Dialog.Action>
        </Dialog.Actions>
      </Dialog.Content>
    </Dialog.Root>
  )
}
