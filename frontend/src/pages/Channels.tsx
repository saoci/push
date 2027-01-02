import { AddPageAction } from "../components/PageControls"
import { useState } from "react"
import {
  Badge,
  Button,
  Empty,
  Switch,
  Tooltip,
  DropdownMenu as Menu,
  Input,
  LayerCard,
  LayerDialog as Dialog,
  Select,
} from "@cloudflare/kumo"
import {
  PencilSimple,
  Trash,
  PaperPlaneTilt,
  DotsThree,
  Key,
  Star,
  Prohibit,
  Power,
  CopySimple,
  ListChecks,
} from "@phosphor-icons/react"
import { api, needsInbox, reason, useRemote, type Channel, type Kind, type Member, type Report } from "../api"
import { Alert, ChannelLogo, ChannelName, types, timestamp } from "../components/Common"
import { ChannelFields, GroupFields, channelValues } from "../components/ChannelFields"
import { ChannelOperations } from "../components/ChannelOperations"
import { OneTimeKey } from "../components/Secrets"

type Connection = {
  channel_id: number
  online: boolean
  connected_at: number | null
  disconnected_at: number | null
  disconnect_code: number | null
  disconnect_reason: string | null
}

function connectionInfo(info?: Connection) {
  if (!info) return ""
  if (info.online && info.connected_at)
    return "连接于 " + timestamp(info.connected_at) + (info.disconnect_code === 4001 ? " · 已替换旧连接" : "")
  return info.disconnected_at ? info.disconnect_reason + " · " + timestamp(info.disconnected_at) : ""
}

type Props = {
  revision: number
  channels: Channel[]
  persist: boolean
  onChange: () => void
  send: (channel: Channel) => void
  onReport: (r: Report | null) => void
}
const options = (Object.keys(types) as Kind[]).map((value) => ({
  value,
  label: <ChannelName kind={value} />,
}))
const prompts = {
  remove: ["删除通道", "删除配置后，已发送的消息记录仍会保留。", "删除"],
  renew: ["重置通道令牌", "旧令牌将立即失效，请同步更新调用脚本。", "重置"],
  revoke: ["撤销通道令牌", "使用该令牌的脚本将无法再推送消息。", "撤销"],
}
type Action = { kind: keyof typeof prompts; ch: Channel }
export default function Channels({ channels, persist, onChange, send, onReport, revision }: Props) {
  const [open, setOpen] = useState(false)
  const [editing, edit] = useState<Channel>()
  const [kind, setKind] = useState<Kind>("webhook")
  const [enabled, enable] = useState(true)
  const [members, setMembers] = useState<Member[]>([])
  const [key, setKey] = useState("")
  const [action, setAction] = useState<Action>()
  const [search, find] = useState("")
  const [filter, select] = useState<string>("all")
  const [error, setError] = useState("")
  const [busy, working] = useState("")
  const [instance, reset] = useState(0)
  const [operation, operate] = useState<Channel | "bulk">()
  const [connectionKey, reveal] = useState("")
  const hasSockets = channels.some((ch) => ch.kind === "websocket")
  const connections = useRemote<Connection[]>("channels/connections", hasSockets ? revision : 0)
  const clients = new Map(connections.error ? [] : connections.data?.map((c) => [c.channel_id, c] as const))
  const visible = channels.filter(
    (c) =>
      (filter === "all" || filter === c.kind) &&
      [c.name, c.note, types[c.kind], String(c.id)].some((s) =>
        s.toLowerCase().includes(search.toLowerCase().trim()),
      ),
  )
  function start(ch?: Channel) {
    edit(ch)
    setKind(ch?.kind ?? "webhook")
    enable(ch?.enabled ?? true)
    setMembers(ch?.members ?? [])
    setError("")
    reset((n) => n + 1)
    setOpen(true)
  }
  async function run(id: string, task: () => Promise<void>) {
    if (busy) return
    working(id)
    setError("")
    onReport(null)
    try {
      await task()
      onChange()
      setAction(undefined)
    } catch (e) {
      setError(reason(e))
    } finally {
      working("")
    }
  }
  function save(form: HTMLFormElement) {
    void run("save", async () => {
      const payload = channelValues(form, kind, members, enabled)
      if (!payload.name) throw new Error("请输入通道名称")
      if (kind === "group" && (members.length < 1 || members.length > 16))
        throw new Error("请选择 1 至 16 个成员")
      await api(editing ? "channels/" + editing.id : "channels", editing ? "PUT" : "POST", payload)
      setOpen(false)
    })
  }
  async function issue(ch: Channel) {
    setKey((await api<{ token: string }>("channels/" + ch.id + "/token", "POST")).token)
  }
  function confirm() {
    if (!action) return
    const { ch, kind } = action
    void run("confirm", async () => {
      if (kind === "renew") await issue(ch)
      else await api("channels/" + ch.id + (kind === "remove" ? "" : "/token"), "DELETE")
    })
  }
  function ask(ch: Channel, kind: keyof typeof prompts) {
    setError("")
    setAction({ ch, kind })
  }
  return (
    <>
      <AddPageAction section="#channels" add={() => start()} />
      <Alert text={!open && !action && !operation ? error || (hasSockets ? connections.error : "") : ""} />
      <LayerCard>
        <LayerCard.Secondary className="panel-head channel-toolbar">
          <Input
            aria-label="搜索通道"
            type="search"
            value={search}
            onChange={(e) => find(e.target.value)}
            placeholder="搜索通道或备注"
          />
          <Select<string>
            aria-label="筛选通道类型"
            items={[{ value: "all", label: "全部类型" }, ...options]}
            value={filter}
            onValueChange={(v) => v && select(v)}
          />
          <div className="actions">
            <Button
              variant="ghost"
              title="批量启停"
              aria-label="批量启停"
              disabled={!!busy || !visible.some((ch) => ch.kind !== "inbox")}
              onClick={() => {
                setError("")
                operate("bulk")
              }}
            >
              <ListChecks size={18} />
              <span className="bulk-label">批量启停</span>
            </Button>
          </div>
        </LayerCard.Secondary>
        <LayerCard.Primary className="flush">
          {visible.length === 0 && <Empty className="panel-empty" size="sm" title="没有匹配的通道" description="请更改搜索词或通道类型。" />}
          {visible.map((ch) => {
            const url = "channels/" + ch.id
            const unavailable = !persist && needsInbox(ch, channels)
            const client = ch.kind === "websocket" ? clients.get(ch.id) : undefined
            const info =
              ch.kind === "inbox"
                ? "仅在消息记录中保存"
                : [
                    types[ch.kind],
                    ch.kind === "group" ? ch.members.length + " 个成员" : "",
                    connectionInfo(client),
                    ch.note,
                  ]
                    .filter(Boolean)
                    .join(" · ")
            return (
              <div className="channel-row" key={ch.id}>
                <div className="channel-info">
                  <ChannelLogo kind={ch.kind} size={28} />
                  <div>
                    <div className="inline-item wrap-items">
                      <strong>{ch.name}</strong>
                      {ch.is_default && <Badge variant="secondary">默认</Badge>}
                      {!ch.enabled && <Badge variant="secondary">已停用</Badge>}
                      {client && ch.enabled && (
                        <Badge variant={client.online ? "success" : "secondary"}>
                          {client.online ? "在线" : "离线"}
                        </Badge>
                      )}
                      {unavailable && <Badge variant="secondary">需开启记录</Badge>}
                      {ch.has_token && (
                        <Tooltip content="已启用独立令牌" render={<span />}>
                          <Key size={15} aria-label="已启用独立令牌" />
                        </Tooltip>
                      )}
                    </div>
                    <p className="muted">{info}</p>
                  </div>
                </div>
                <div className="actions">
                  <Button
                    title="发送一条真实测试消息"
                    aria-label={"测试 " + ch.name}
                    disabled={!ch.enabled || unavailable || !!busy}
                    loading={busy === url + "/test"}
                    onClick={() =>
                      void run(url + "/test", async () =>
                        onReport(await api<Report>(url + "/test", "POST")),
                      )
                    }
                  >
                    测试
                  </Button>
                  <Button
                    title="发送消息"
                    aria-label={"发送到 " + ch.name}
                    disabled={!ch.enabled || unavailable}
                    shape="square"
                    variant="ghost"
                    icon={PaperPlaneTilt}
                    onClick={() => send(ch)}
                  />
                  <Button
                    title={ch.kind === "inbox" ? "内置通道不可修改" : "编辑"}
                    disabled={ch.kind === "inbox"}
                    aria-label={"编辑 " + ch.name}
                    shape="square"
                    variant="ghost"
                    icon={PencilSimple}
                    onClick={() => start(ch)}
                  />
                  <Menu>
                    <Menu.Trigger
                      render={
                        <Button
                          disabled={!!busy}
                          aria-label={"管理 " + ch.name}
                          title="更多操作"
                          variant="ghost"
                          shape="square"
                        />
                      }
                    >
                      <DotsThree size={20} weight="bold" />
                    </Menu.Trigger>
                    <Menu.Content align="end">
                      <Menu.Group>
                        <Menu.Label>
                          {ch.created_at ? "创建于 " + timestamp(ch.created_at) : "通道 #" + ch.id}
                        </Menu.Label>
                        <Menu.Item
                          icon={Star}
                          disabled={ch.is_default || !ch.enabled || unavailable}
                          onClick={() => void run(url, () => api(url + "/default", "PUT"))}
                        >
                          设为默认
                        </Menu.Item>
                        {ch.kind !== "inbox" && (
                          <Menu.Item
                            icon={CopySimple}
                            onClick={() => {
                              setError("")
                              operate(ch)
                            }}
                          >
                            复制通道
                          </Menu.Item>
                        )}
                        <Menu.Item
                          icon={Key}
                          onClick={() =>
                            ch.has_token ? ask(ch, "renew") : void run(url, () => issue(ch))
                          }
                        >
                          {ch.has_token ? "重置通道令牌" : "生成通道令牌"}
                        </Menu.Item>
                        {ch.has_token && (
                          <Menu.Item icon={Prohibit} onClick={() => ask(ch, "revoke")}>
                            撤销通道令牌
                          </Menu.Item>
                        )}
                        {ch.kind !== "inbox" && (
                          <Menu.Item
                            icon={Power}
                            disabled={ch.is_default}
                            onClick={() =>
                              void run(url, () =>
                                api(url, "PUT", { name: ch.name, kind: ch.kind, enabled: !ch.enabled }),
                              )
                            }
                          >
                            {ch.enabled ? "停用" : "启用"}
                          </Menu.Item>
                        )}
                      </Menu.Group>
                      {ch.kind !== "inbox" && (
                        <>
                          <Menu.Separator />
                          <Menu.Item
                            icon={Trash}
                            variant="danger"
                            disabled={ch.is_default}
                            onClick={() => ask(ch, "remove")}
                          >
                            删除通道
                          </Menu.Item>
                        </>
                      )}
                    </Menu.Content>
                  </Menu>
                </div>
              </div>
            )
          })}
        </LayerCard.Primary>
      </LayerCard>
      <Dialog.Root open={open} onOpenChange={setOpen} dismissDisabled={!!busy}>
        <Dialog.Content closeLabel="关闭">
          <Dialog.Title>{editing ? "编辑通道" : "添加通道"}</Dialog.Title>
          <Dialog.Body>
            <form
              id="channel"
              key={instance}
              className="fields"
              onSubmit={(e) => {
                e.preventDefault()
                save(e.currentTarget)
              }}
            >
              <Select<Kind>
                label="通道类型"
                items={options.filter((o) => o.value !== "inbox")}
                disabled={!!editing}
                value={kind}
                onValueChange={(v) => {
                  if (v) {
                    setKind(v)
                    setError("")
                  }
                }}
              />
              <Input
                name="name"
                label="通道名称"
                required
                maxLength={48}
                defaultValue={editing?.name}
                placeholder="例如，生产告警"
              />
              <Input
                name="note"
                label="备注（选填）"
                maxLength={180}
                defaultValue={editing?.note}
                placeholder="用于区分环境或用途"
              />
              {kind === "group" ? (
                <GroupFields channels={channels} members={members} onChange={setMembers} />
              ) : (
                <ChannelFields kind={kind} editing={editing} key={kind} />
              )}
              <Switch
                controlFirst
                label="启用通道"
                checked={enabled}
                onCheckedChange={enable}
                disabled={editing?.is_default}
              />
              <Alert text={error} />
            </form>
          </Dialog.Body>
          <Dialog.Actions dismissLabel="取消">
            <Dialog.Action type="submit" form="channel" loading={busy === "save"}>
              保存
            </Dialog.Action>
          </Dialog.Actions>
        </Dialog.Content>
      </Dialog.Root>
      <Dialog.Alert
        open={!!action}
        onOpenChange={(v) => {
          if (!v) {
            setError("")
            setAction(undefined)
          }
        }}
        dismissDisabled={!!busy}
      >
        <Dialog.Content size="sm" closeLabel="关闭">
          <Dialog.Title>{action && prompts[action.kind][0]}</Dialog.Title>
          <Dialog.Body>
            <p>
              「{action?.ch.name}」{action && prompts[action.kind][1]}
            </p>
            <Alert text={error} />
          </Dialog.Body>
          <Dialog.Actions dismissLabel="取消">
            <Dialog.Action variant="destructive" loading={!!busy} onClick={confirm}>
              {action && prompts[action.kind][2]}
            </Dialog.Action>
          </Dialog.Actions>
        </Dialog.Content>
      </Dialog.Alert>
      {operation && (
        <ChannelOperations
          operation={operation}
          channels={channels}
          visible={visible}
          close={() => operate(undefined)}
          complete={(newKey) => {
            operate(undefined)
            reveal(newKey)
            onReport(null)
            onChange()
          }}
        />
      )}
      <OneTimeKey label="WebSocket 连接密钥" value={connectionKey} close={() => reveal("")} />
      <OneTimeKey label="通道令牌" value={key} close={() => setKey("")} />
    </>
  )
}
