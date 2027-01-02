import { useState } from "react"
import { Badge, Button, Checkbox, Empty, Input, LayerCard, LayerDialog as Dialog, RefreshButton, Select, Switch } from "@cloudflare/kumo"
import { ArrowsClockwise, Key, PencilSimple, Plus, Trash } from "@phosphor-icons/react"
import { api, reason, useRemote, type Channel } from "../api"
import { Alert, ChannelName, timestamp } from "./Common"
import { ChannelRows } from "./PageLoading"
import { OneTimeKey } from "./Secrets"

interface Permissions {
  channel_id: number | null
  can_send: boolean
  can_status: boolean
  can_retry: boolean
  enabled: boolean
}
interface Token extends Permissions {
  id: number
  name: string
  rpm: number
  expires_at: number | null
  last_used_at: number | null
  expired: boolean
}
type Confirmation = { token: Token; action: "轮换" | "撤销" }

function grants(token: Permissions) {
  return [token.can_send && "发送", token.can_status && "查询", token.can_retry && "重试"]
    .filter(Boolean)
    .join("、")
}

export function TokenManager({ channels }: { channels: Channel[] }) {
  const [revision, refresh] = useState(0)
  const { data, error, loading } = useRemote<Token[]>("tokens", revision)
  const [active, edit] = useState<Token>()
  const [policy, setPolicy] = useState<Permissions>()
  const [confirmation, ask] = useState<Confirmation>()
  const [problem, report] = useState("")
  const [busy, working] = useState(false)
  const [secret, reveal] = useState("")

  function open(token?: Token) {
    report("")
    edit(token)
    setPolicy({
      channel_id: token ? token.channel_id : channels.find((ch) => ch.is_default)?.id ?? 1,
      can_send: token?.can_send ?? true,
      can_status: token?.can_status ?? true,
      can_retry: token?.can_retry ?? false,
      enabled: token?.enabled ?? true,
    })
  }

  async function run(task: () => Promise<void>) {
    if (busy) return
    report("")
    working(true)
    try {
      await task()
      setPolicy(undefined)
      ask(undefined)
      refresh((n) => n + 1)
    } catch (e) {
      report(reason(e))
    } finally {
      working(false)
    }
  }

  function save(form: HTMLFormElement) {
    if (!policy) return
    if (!grants(policy)) return report("请至少选择一项权限")
    const fields = new FormData(form)
    const expires = String(fields.get("expires") ?? "")
    const deadline = expires ? new Date(expires).getTime() : null
    if (deadline !== null && (!Number.isFinite(deadline) || deadline <= Date.now()))
      return report("请选择未来的到期时间，或清空后长期有效")
    const payload = {
      ...policy,
      name: String(fields.get("name") ?? "").trim(),
      rpm: Number(fields.get("rpm")),
      expires_at: deadline === null ? null : Math.floor(deadline / 1000),
    }
    void run(async () => {
      if (active) await api("tokens/" + active.id, "PUT", payload)
      else reveal((await api<{ token: string }>("tokens", "POST", payload)).token)
    })
  }

  function confirm() {
    if (!confirmation) return
    const path = "tokens/" + confirmation.token.id
    void run(async () => {
      if (confirmation.action === "撤销") await api(path, "DELETE")
      else reveal((await api<{ token: string }>(path + "/rotate", "POST")).token)
    })
  }

  return (
    <>
      <LayerCard>
        <LayerCard.Secondary className="panel-head wrap-items">
          <h2>应用令牌</h2>
          <div className="actions">
            <RefreshButton
              title="刷新使用记录"
              aria-label="刷新令牌使用记录"
              variant="ghost"
              loading={loading}
              disabled={busy}
              onClick={() => refresh((n) => n + 1)}
            />
            <Button icon={Plus} disabled={!channels.length || busy} onClick={() => open()}>
              添加令牌
            </Button>
          </div>
        </LayerCard.Secondary>
        <LayerCard.Primary className="flush">
          <Alert text={error} />
          {!data?.length && !error && (
            loading && !data ? (
              <div role="status" aria-label="正在加载应用令牌" aria-busy="true"><ChannelRows kind="tokens" /></div>
            ) : (
              <Empty
                className="panel-empty"
                size="sm"
                icon={<Key size={24} />}
                title="暂无应用令牌"
                description="为每个应用单独签发令牌，分别设置通道、权限、有效期和请求上限。"
              />
            )
          )}
          {data?.map((token) => {
            const channel = channels.find((ch) => ch.id === token.channel_id)
            const scope = token.channel_id === null ? "全部通道" : channel?.name ?? "通道已删除"
            const state = token.expired
              ? "已过期"
              : !token.enabled
                ? "已停用"
                : token.channel_id !== null && !channel?.enabled
                  ? "通道不可用"
                  : ""
            return (
              <div key={token.id} className="channel-row">
                <div className="channel-info">
                  <Key size={22} aria-hidden />
                  <div>
                    <div className="inline-item wrap-items">
                      <strong>{token.name}</strong>
                      <Badge variant={state ? "secondary" : "success"}>{state || "已启用"}</Badge>
                    </div>
                    <p>{scope} · {grants(token)} · 每分钟 {token.rpm} 次</p>
                    <p className="muted">
                      {token.expires_at ? timestamp(token.expires_at) + " 到期" : "长期有效"}
                      {" · "}
                      {token.last_used_at ? "最近使用 " + timestamp(token.last_used_at) : "尚未使用"}
                    </p>
                  </div>
                </div>
                <div className="actions">
                  <Button icon={PencilSimple} aria-label={"编辑令牌 " + token.name} onClick={() => open(token)}>
                    编辑
                  </Button>
                  {(["轮换", "撤销"] as const).map((action) => (
                    <Button
                      key={action}
                      icon={action === "轮换" ? ArrowsClockwise : Trash}
                      title={action + "令牌"}
                      aria-label={action + "令牌 " + token.name}
                      variant="ghost"
                      shape="square"
                      onClick={() => {
                        report("")
                        ask({ token, action })
                      }}
                    />
                  ))}
                </div>
              </div>
            )
          })}
        </LayerCard.Primary>
      </LayerCard>

      <Dialog.Root open={!!policy} onOpenChange={(v) => !v && setPolicy(undefined)} dismissDisabled={busy}>
        <Dialog.Content closeLabel="关闭">
          <Dialog.Title>{active ? "编辑" : "添加"}应用令牌</Dialog.Title>
          <Dialog.Body>
            {policy && (
              <form
                id="token-policy"
                className="fields"
                onSubmit={(e) => {
                  e.preventDefault()
                  save(e.currentTarget)
                }}
              >
                <Input
                  name="name"
                  required
                  label="令牌名称"
                  placeholder="例如，NAS 监控"
                  maxLength={48}
                  defaultValue={active?.name}
                />
                <Select<string>
                  label="允许使用的通道"
                  value={String(policy.channel_id ?? "all")}
                  disabled={!!active}
                  items={{
                    ...Object.fromEntries(channels.map((ch) => [String(ch.id), {
                      label: <ChannelName kind={ch.kind} name={ch.name + (ch.enabled ? "" : "（已停用）")} />,
                      disabled: !ch.enabled,
                    }])),
                    all: "全部通道",
                  }}
                  onValueChange={(value) =>
                    value && setPolicy({ ...policy, channel_id: value === "all" ? null : Number(value) })
                  }
                />
                <p className="muted">
                  {policy.channel_id === null
                    ? "可指定任意已启用通道和接收人。"
                    : "只向所选通道或群组的预设接收人发送。"}
                  签发后如需更换通道，请新建令牌。
                </p>
                <fieldset>
                  <legend>调用权限</legend>
                  <div className="inline-item wrap-items">
                    <Checkbox
                      label="发送消息"
                      checked={policy.can_send}
                      onCheckedChange={(v) => setPolicy({ ...policy, can_send: v })}
                    />
                    <Checkbox
                      label="查询状态"
                      checked={policy.can_status}
                      onCheckedChange={(v) => setPolicy({ ...policy, can_status: v })}
                    />
                    <Checkbox
                      label="重试明确失败项"
                      checked={policy.can_retry}
                      onCheckedChange={(v) => setPolicy({ ...policy, can_retry: v })}
                    />
                  </div>
                </fieldset>
                <p className="muted">查询和重试仅限此令牌发起的批次。三种操作共用请求限额。</p>
                <Input
                  name="rpm"
                  type="number"
                  label="每分钟请求上限"
                  required
                  min={1}
                  max={60000}
                  defaultValue={active?.rpm ?? 120}
                />
                <Input
                  type="datetime-local"
                  name="expires"
                  label="到期时间"
                  step={1}
                  defaultValue={active?.expires_at ? timestamp(active.expires_at).replace(" ", "T") : ""}
                  description="按当前设备时区填写，留空表示长期有效。"
                />
                <Switch
                  label="启用令牌"
                  checked={policy.enabled}
                  onCheckedChange={(v) => setPolicy({ ...policy, enabled: v })}
                />
                <Alert text={problem} />
              </form>
            )}
          </Dialog.Body>
          <Dialog.Actions dismissLabel="取消">
            <Dialog.Action type="submit" form="token-policy" loading={busy}>
              {active ? "保存" : "生成令牌"}
            </Dialog.Action>
          </Dialog.Actions>
        </Dialog.Content>
      </Dialog.Root>

      <Dialog.Alert open={!!confirmation} onOpenChange={(v) => !v && ask(undefined)} dismissDisabled={busy}>
        <Dialog.Content size="sm" closeLabel="关闭">
          <Dialog.Title>{confirmation?.action}应用令牌</Dialog.Title>
          <Dialog.Body>
            <p>
              「{confirmation?.token.name}」的旧令牌将立即失效。
              {confirmation?.action === "轮换"
                ? "新令牌沿用当前配置，仅显示一次，无法查询或重试旧令牌的批次。"
                : "撤销后无法恢复。"}
            </p>
            <Alert text={problem} />
          </Dialog.Body>
          <Dialog.Actions dismissLabel="取消">
            <Dialog.Action variant="destructive" onClick={confirm} loading={busy}>
              确认{confirmation?.action}
            </Dialog.Action>
          </Dialog.Actions>
        </Dialog.Content>
      </Dialog.Alert>
      <OneTimeKey label="应用令牌" value={secret} close={() => reveal("")} />
    </>
  )
}
