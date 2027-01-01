import { useState } from "react"
import {
  Badge,
  Button,
  Checkbox,
  Input,
  LayerCard,
  LayerDialog as Dialog,
  Select,
} from "@cloudflare/kumo"
import { PencilSimple, Plus, Trash, PaperPlaneTilt } from "@phosphor-icons/react"
import { api, reason, type Channel, type Kind } from "../api"
import { Alert, ChannelName, types } from "../components/Common"

type Params = { channels: Channel[]; onChange: () => void; send: (channel: Channel) => void }
const options = (Object.keys(types) as Kind[])
  .filter((k) => k !== "inbox")
  .map((k) => ({ value: k, label: types[k] }))
const hints: Record<Kind, string> = {
  inbox: "仅在消息记录中保存",
  webhook: "接收 JSON 的 HTTP(S) 地址，默认仅允许公网",
  telegram: "从 BotFather 获取的机器人令牌",
  feishu: "飞书或 Lark 自定义机器人的 Webhook 地址",
  wecom: "企业微信群机器人的 Webhook 地址",
  dingtalk: "钉钉群机器人的 Webhook 地址，支持关键词校验",
  discord: "Discord 频道的 Webhook 地址",
  bark: "Bark 官方服务器上的设备密钥",
}

export function Channels({ channels, onChange, send }: Params) {
  const [editing, setEditing] = useState<Channel>()
  const [removing, setRemoving] = useState<Channel>()
  const [open, setOpen] = useState(false)
  const [kind, setKind] = useState<Kind>("webhook")
  const [enabled, setEnabled] = useState(true)
  const [error, setError] = useState("")
  const [busy, setBusy] = useState(false)

  function edit(ch?: Channel) {
    setEditing(ch)
    setKind(ch?.kind || "webhook")
    setEnabled(ch?.enabled ?? true)
    setError("")
    setOpen(true)
  }
  async function change(url: string, method: string, data?: unknown) {
    if (busy) return
    setBusy(true)
    setError("")
    try {
      await api("channels" + url, method, data)
      setOpen(false)
      setRemoving(undefined)
      onChange()
    } catch (e) {
      setError(reason(e))
    } finally {
      setBusy(false)
    }
  }
  function save(form: HTMLFormElement) {
    const fields = new FormData(form)
    const field = (key: string) => String(fields.get(key) ?? "").trim()
    if (!field("name")) return setError("请输入通道名称")
    void change(editing ? "/" + editing.id : "", editing ? "PUT" : "POST", {
      kind,
      name: field("name"),
      secret: field("secret"),
      target: field("target"),
      enabled,
    })
  }
  return (
    <>
      <Alert text={!open && !removing ? error : ""} />
      <LayerCard>
        <LayerCard.Secondary className="panel-head">
          <span>已启用 {channels.filter((c) => c.enabled).length} 个通道</span>
          <Button icon={Plus} onClick={() => edit()}>
            添加通道
          </Button>
        </LayerCard.Secondary>
        <LayerCard.Primary className="flush">
          {channels.map((ch) => (
            <div className="channel-row" key={ch.id}>
              <div className="channel-info">
                <div className="inline-item">
                  <ChannelName kind={ch.kind} name={ch.name} />
                  {ch.is_default && (
                    <Badge variant="info" className="push-badge">
                      默认
                    </Badge>
                  )}
                  {!ch.enabled && (
                    <Badge className="push-badge" variant="secondary">
                      已停用
                    </Badge>
                  )}
                </div>
                <p className="muted">{ch.kind === "inbox" ? hints.inbox : types[ch.kind]}</p>
              </div>
              <div className="inline-item actions">
                {!ch.is_default && ch.enabled && (
                  <Button
                    variant="ghost"
                    disabled={busy}
                    onClick={() => change("/" + ch.id + "/default", "PUT")}
                  >
                    设为默认
                  </Button>
                )}
                {ch.enabled && (
                  <Button
                    aria-label={"发送到 " + ch.name}
                    title="发送消息"
                    shape="square"
                    icon={PaperPlaneTilt}
                    onClick={() => send(ch)}
                  />
                )}
                {ch.kind !== "inbox" && (
                  <>
                    <Button
                      aria-label={"编辑 " + ch.name}
                      title="编辑"
                      shape="square"
                      icon={PencilSimple}
                      onClick={() => edit(ch)}
                    />
                    <Button
                      aria-label={"删除 " + ch.name}
                      title={ch.is_default ? "请先设置其他默认通道" : "删除"}
                      disabled={ch.is_default}
                      shape="square"
                      icon={Trash}
                      onClick={() => {
                        setError("")
                        setRemoving(ch)
                      }}
                    />
                  </>
                )}
              </div>
            </div>
          ))}
        </LayerCard.Primary>
      </LayerCard>
      <Dialog.Root open={open} onOpenChange={setOpen} dismissDisabled={busy}>
        <Dialog.Content closeLabel="关闭">
          <Dialog.Title>{editing ? "编辑通道" : "添加通道"}</Dialog.Title>
          <Dialog.Body>
            <form
              id="channel"
              className="fields"
              onSubmit={(e) => {
                e.preventDefault()
                save(e.currentTarget)
              }}
            >
              <Select<Kind>
                label="通道类型"
                items={options}
                disabled={!!editing}
                value={kind}
                onValueChange={(v) => v && setKind(v)}
              />
              <Input
                label="通道名称"
                name="name"
                defaultValue={editing?.name}
                placeholder="例如，运维告警"
                maxLength={48}
                required
              />
              <Input
                key={kind}
                label={
                  kind === "telegram" ? "Bot Token" : kind === "bark" ? "Device Key" : "Webhook URL"
                }
                description={hints[kind]}
                name="secret"
                type="password"
                autoComplete="new-password"
                maxLength={2048}
                required={!editing}
                placeholder={editing ? "留空保留原配置" : "请输入"}
              />
              {kind === "telegram" && (
                <Input
                  label="Chat ID"
                  name="target"
                  maxLength={128}
                  placeholder={editing ? "留空保留原配置" : "会话 ID 或 @频道名"}
                  required={!editing}
                />
              )}
              <Checkbox
                controlFirst
                label="启用通道"
                disabled={editing?.is_default}
                checked={enabled}
                onCheckedChange={setEnabled}
              />
              <Alert text={error} />
            </form>
          </Dialog.Body>
          <Dialog.Actions dismissLabel="取消">
            <Dialog.Action loading={busy} type="submit" form="channel">
              保存
            </Dialog.Action>
          </Dialog.Actions>
        </Dialog.Content>
      </Dialog.Root>
      <Dialog.Alert
        open={!!removing}
        onOpenChange={(v) => {
          if (!v) {
            setRemoving(undefined)
            setError("")
          }
        }}
        dismissDisabled={busy}
      >
        <Dialog.Content size="sm" closeLabel="关闭">
          <Dialog.Title>删除通道</Dialog.Title>
          <Dialog.Body>
            <p>删除「{removing?.name}」的配置？已发送的消息记录会保留。</p>
            <Alert text={error} />
          </Dialog.Body>
          <Dialog.Actions dismissLabel="取消">
            <Dialog.Action
              variant="destructive"
              loading={busy}
              onClick={() => change("/" + removing?.id, "DELETE")}
            >
              删除
            </Dialog.Action>
          </Dialog.Actions>
        </Dialog.Content>
      </Dialog.Alert>
    </>
  )
}
