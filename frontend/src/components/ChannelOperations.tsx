import { useState } from "react"
import { Button, Checkbox, Input, LayerDialog as Dialog, Select } from "@cloudflare/kumo"
import { api, reason, type Channel } from "../api"
import { Alert, ChannelName } from "./Common"

type Props = {
  operation: Channel | "bulk"
  channels: Channel[]
  visible: Channel[]
  close: () => void
  complete: (key: string) => void
}

function copyName(source: string, channels: Channel[]) {
  const names = new Set(channels.map((c) => c.name))
  for (let i = 1; ; i++) {
    const suffix = i === 1 ? " 副本" : " 副本 " + i
    const name = [...source].slice(0, 48 - suffix.length).join("") + suffix
    if (!names.has(name)) return name
  }
}

export function ChannelOperations({ operation, channels, visible, close, complete }: Props) {
  const copy = operation === "bulk" ? undefined : operation
  const [enable, setEnable] = useState(visible.some((ch) => !ch.enabled))
  const [selected, setSelected] = useState<number[]>([])
  const [error, setError] = useState("")
  const [busy, setBusy] = useState(false)
  const primary = channels.find((ch) => ch.is_default)
  const protectedIds = new Set(primary?.members.map((m) => m.id))
  const options = visible.filter(
    (ch) =>
      ch.kind !== "inbox" &&
      ch.enabled !== enable &&
      (enable || (!ch.is_default && !protectedIds.has(ch.id))),
  )
  const ids = options.filter((ch) => selected.includes(ch.id)).map((ch) => ch.id)
  const verb = enable ? "启用" : "停用"
  async function submit(form: HTMLFormElement) {
    if (busy || (!copy && ids.length === 0)) return
    setBusy(true)
    setError("")
    try {
      if (copy) {
        const name = String(new FormData(form).get("name") ?? "").trim()
        if (!name) throw new Error("请输入副本名称")
        const result = await api<{ connection_key: string | null }>(
          "channels/" + copy.id + "/copy",
          "POST",
          { name },
        )
        complete(result.connection_key ?? "")
      } else {
        await api("channels/enabled", "PUT", { ids, enabled: enable })
        complete("")
      }
    } catch (e) {
      setError(reason(e))
      setBusy(false)
    }
  }
  return (
    <Dialog.Root open onOpenChange={(v) => !v && close()} dismissDisabled={busy}>
      <Dialog.Content closeLabel="关闭">
        <Dialog.Title>{copy ? "复制通道" : "批量启停"}</Dialog.Title>
        <Dialog.Body>
          <form
            id="channel-operation"
            className="fields"
            onSubmit={(e) => {
              e.preventDefault()
              void submit(e.currentTarget)
            }}
          >
            {copy ? (
              <>
                <Input
                  name="name"
                  label="副本名称"
                  maxLength={48}
                  required
                  defaultValue={copyName(copy.name, channels)}
                />
                <p className="muted">
                  副本默认停用，不继承推送令牌或默认通道设置。
                  {copy.kind === "websocket"
                    ? "将生成新的客户端连接密钥，创建时只显示一次。"
                    : copy.kind === "group"
                      ? "保留成员顺序和接收人，成员仍指向原通道。"
                      : "服务端会保留原通道的配置和凭据。"}
                </p>
              </>
            ) : (
              <>
                <Select<string>
                  label="操作"
                  items={[
                    { value: "enable", label: "启用通道" },
                    { value: "disable", label: "停用通道" },
                  ]}
                  value={enable ? "enable" : "disable"}
                  onValueChange={(value) => {
                    if (!value) return
                    setEnable(value === "enable")
                    setSelected([])
                    setError("")
                  }}
                />
                <fieldset>
                  <legend>当前筛选中可{verb}的通道</legend>
                  {options.length ? (
                    <>
                      <div className="inline-item wrap-items">
                        <Button
                          type="button"
                          variant="ghost"
                          onClick={() =>
                            setSelected(ids.length === options.length ? [] : options.map((c) => c.id))
                          }
                        >
                          {ids.length === options.length ? "取消全选" : "全选"}
                        </Button>
                        <span className="muted">已选 {ids.length} / {options.length}</span>
                      </div>
                      <div className="choices">
                        {options.map((ch) => (
                          <Checkbox
                            key={ch.id}
                            controlFirst
                            label={<ChannelName kind={ch.kind} name={ch.name} />}
                            checked={selected.includes(ch.id)}
                            onCheckedChange={(checked) =>
                              setSelected((prev) =>
                                checked ? [...prev, ch.id] : prev.filter((id) => id !== ch.id),
                              )
                            }
                          />
                        ))}
                      </div>
                    </>
                  ) : (
                    <p className="muted">没有可{verb}的通道，请切换操作或调整筛选。</p>
                  )}
                </fieldset>
                <p className="muted">
                  {!enable && "默认通道及默认群组的成员不可停用。停用会断开已连接的客户端。"}
                  如果任一通道有排队任务，所有选择都将保持原状。
                </p>
              </>
            )}
            <Alert text={error} />
          </form>
        </Dialog.Body>
        <Dialog.Actions dismissLabel="取消">
          <Dialog.Action
            type="submit"
            form="channel-operation"
            variant={!copy && !enable ? "destructive" : "primary"}
            loading={busy}
            disabled={!copy && !ids.length}
          >
            {copy ? "创建副本" : verb + " " + ids.length + " 个通道"}
          </Dialog.Action>
        </Dialog.Actions>
      </Dialog.Content>
    </Dialog.Root>
  )
}
