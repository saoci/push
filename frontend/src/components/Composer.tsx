import { useEffect, useState } from "react"
import { Checkbox, Input, LayerDialog as Dialog, Textarea } from "@cloudflare/kumo"
import { api, reason, type Draft, type Channel, type Report } from "../api"
import { Alert, ChannelName } from "./Common"

interface Props {
  draft: Draft | null
  channels: Channel[]
  onClose: () => void
  onSent: (report: Report) => void
}

export function Composer({ draft, channels, onClose, onSent }: Props) {
  const [sending, setSending] = useState(false)
  const [error, setError] = useState("")
  const [selected, setSelected] = useState<string[]>([])
  useEffect(() => {
    if (draft) {
      setSelected(draft.channels)
      setError("")
    }
  }, [draft])
  const available = channels.filter((ch) => ch.enabled)
  function toggle(name: string, checked: boolean) {
    setSelected((prev) => (checked ? [...prev, name] : prev.filter((x) => x !== name)))
  }
  async function submit(form: HTMLFormElement) {
    if (sending) return
    const fields = new FormData(form)
    const content = String(fields.get("content"))
    if (!content.trim()) return setError("请输入消息内容")
    if (!selected.length || selected.length > 16) return setError("请选择 1 至 16 个通道")
    setSending(true)
    setError("")
    try {
      const report = await api<Report>("send", "POST", {
        title: fields.get("title"),
        content,
        channels: selected,
      })
      onSent(report)
      onClose()
    } catch (err) {
      setError(reason(err))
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
            onSubmit={(event) => {
              event.preventDefault()
              void submit(event.currentTarget)
            }}
          >
            <fieldset>
              <legend>推送通道</legend>
              <div className="choices">
                {available.map((ch) => (
                  <Checkbox
                    key={ch.id}
                    controlFirst
                    label={<ChannelName kind={ch.kind} name={ch.name} />}
                    checked={selected.includes(ch.name)}
                    onCheckedChange={(v) => toggle(ch.name, v)}
                  />
                ))}
              </div>
            </fieldset>
            <Input
              label="消息标题（选填）"
              name="title"
              maxLength={200}
              defaultValue={draft?.title}
              placeholder="例如，生产环境部署完成"
            />
            <Textarea
              required
              label="消息内容"
              name="content"
              maxLength={12000}
              rows={5}
              defaultValue={draft?.content}
              placeholder="输入要推送的内容"
            />
            <Alert text={error} />
          </form>
        </Dialog.Body>
        <Dialog.Actions dismissLabel="取消">
          <Dialog.Action form="send" type="submit" loading={sending} disabled={!selected.length}>
            发送到 {selected.length} 个通道
          </Dialog.Action>
        </Dialog.Actions>
      </Dialog.Content>
    </Dialog.Root>
  )
}
