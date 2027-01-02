import { useState } from "react"
import { Autocomplete, Button, Input, LayerDialog as Dialog, Select, Switch } from "@cloudflare/kumo"
import { api, reason, type Channel } from "../api"
import type { DialogVisibility } from "../hooks/useDialogState"
import { channelReady, type DnsAccount, type DnsIndex, type DnsZone } from "../dns"
import { DnsZoneChecklist, type ZoneChoice } from "./DnsZoneChecklist"
import { Alert, notify, timestamp } from "./Common"
import { SecretField } from "./Secrets"
import { TextAction } from "./TextAction"

interface DialogProps {
  visibility?: DialogVisibility
  close: () => void
  saved: () => void
}

interface AccountProps extends DialogProps {
  account?: DnsAccount
  index: DnsIndex
  channels: Channel[]
}

export function DnsAccountForm({ account, index, channels, visibility, close, saved }: AccountProps) {
  const [provider, choose] = useState(account?.provider ?? index.providers[0]?.key)
  const [config, setConfig] = useState(account?.config ?? {})
  const [cleared, clear] = useState<string[]>([])
  const [send, setSend] = useState(account?.notify ?? true)
  const [watch, setWatch] = useState(account?.watch ?? false)
  const [channel, setChannel] = useState(String(account?.channel_id ?? "default"))
  const [busy, setBusy] = useState<"verify" | "save">()
  const [error, setError] = useState("")
  const [count, setCount] = useState<number>()
  const [selective, setSelective] = useState(!!account?.selection)
  const [choices, setChoices] = useState<ZoneChoice[]>()
  const [picked, pick] = useState(() => new Set(account?.selection))
  const [credentialsChanged, markChanged] = useState(false)
  const needsList = selective && (!account?.selection || credentialsChanged)
  const spec = index.providers.find((p) => p.key === provider)
  const primary = channels.find((c) => c.is_default)
  const selected = channel === "default" ? primary : channels.find((c) => String(c.id) === channel)
  const unavailable = send && !channelReady(selected, channels)
  const moved = !!account && (account.config.endpoint ?? "") !== (config.endpoint ?? "").trim()

  function reset() {
    setError("")
    setCount(undefined)
    setChoices(undefined)
    markChanged(true)
  }

  function update(key: string, value: string) {
    reset()
    setConfig((config) => ({ ...config, [key]: value }))
  }

  async function submit(form: HTMLFormElement, verify: boolean) {
    if (busy || !spec) return
    setError("")
    if (!verify && selective && (needsList && !choices || choices && !picked.size)) {
      return setError("请获取列表并至少选择一个域名")
    }
    const data = new FormData(form)
    const name = String(data.get("name") ?? "").trim()
    if (!verify && !name) return setError("请填写账号名称")
    if (!verify && unavailable) return setError("请先选择可用的通知通道，或关闭通知")
    // Only currently displayed fields belong to this provider. Do not put
    // secrets into account state or send an empty replacement on edit.
    const values: Record<string, string> = {}
    for (const field of spec.fields) {
      if (cleared.includes(field.key)) continue
      const value = field.secret
        ? String(data.get(field.key) ?? "")
        : (config[field.key] ?? field.choices[0]?.[0] ?? "").trim()
      if (!value && (field.secret && moved || !field.optional && !(field.secret && account))) {
        return setError("请填写" + field.label)
      }
      if (!field.secret || value) values[field.key] = value
    }
    const credentials = {
      provider, config: values, revision: account?.revision, clear_secrets: cleared.length ? cleared : undefined,
    }
    setBusy(verify ? "verify" : "save")
    try {
      if (verify) {
        const result = await api<{ count: number; zones: ZoneChoice[] }>("dns/accounts/verify", "POST", { ...credentials, id: account?.id })
        setCount(result.count)
        setChoices(result.zones)
        const previous = choices ? picked : account?.selection ? new Set(account.selection) : undefined
        pick(new Set(result.zones?.filter((z) => previous ? previous.has(z.key) : !!account).map((z) => z.key)))
      } else {
        await api(account ? "dns/accounts/" + account.id : "dns/accounts", account ? "PUT" : "POST", {
          ...credentials, name, notify: send, watch,
          import: selective ? (choices ? { only: [...picked] } : undefined) : account?.selection ? "all" : undefined,
          channel_id: channel === "default" ? null : Number(channel),
        })
        notify(account ? "账号已保存" : "账号已添加", index.accounts.length
          ? "已同步服务商域名。"
          : "已同步服务商域名。请将 DATA_DIR/dns.key 与 PostgreSQL 数据库分别备份。")
        saved()
      }
    } catch (e) {
      setError(reason(e))
    } finally {
      setBusy(undefined)
    }
  }

  return (
    <Dialog.Root {...(visibility ?? { open: true })} onOpenChange={(v) => !v && close()} dismissDisabled={!!busy}>
      <Dialog.Content size="lg" closeLabel="关闭">
        <Dialog.Title>{account ? "编辑服务商账号" : "添加服务商账号"}</Dialog.Title>
        <Dialog.Body>
          <form
            id="dns-account"
            autoComplete="off"
            className="fields dns-form"
            onSubmit={(e) => {
              e.preventDefault()
              void submit(e.currentTarget, false)
            }}
          >
            <div className="dns-form-row">
              <Select<string>
                label="服务商" aria-label="服务商" value={provider}
                disabled={!!account || !!busy}
                items={index.providers.map((p) => ({ value: p.key, label: p.name }))}
                onValueChange={(value) => {
                  if (value && value !== provider && !account) {
                    choose(value)
                    setConfig({})
                    reset()
                  }
                }}
              />
              <Input
                name="name" label="账号名称" required maxLength={80} disabled={!!busy}
                defaultValue={account?.name} placeholder="例如，生产环境"
              />
            </div>
            {spec && (
              <div className="fields" key={provider}>
                {spec.note && <p className="muted">{spec.note}</p>}
                {moved && <p role="status">服务地址已更改，请重新填写全部密钥。</p>}
                {spec.fields.map(({ key, label, secret, optional, choices }) => {
                  if (secret) return (
                    <div className="fields" key={key + "/" + (config.endpoint ?? "")}>
                      {!cleared.includes(key) && (
                        <SecretField
                          name={key} label={label} autoComplete="new-password" disabled={!!busy}
                          required={moved || (!optional && !account)}
                          placeholder={account && !moved ? "留空保留原值" : undefined}
                          onChange={reset}
                        />
                      )}
                      {account && optional && (
                        <Switch
                          label={"移除已保存的 " + label} checked={cleared.includes(key)} disabled={!!busy}
                          aria-label={"移除已保存的 " + label}
                          onCheckedChange={(v) => {
                            clear((keys) => v ? [...keys, key] : keys.filter((k) => k !== key))
                            reset()
                          }}
                        />
                      )}
                    </div>
                  )
                  if (choices.length) return (
                    <Select<string>
                      key={key} label={label} aria-label={label} disabled={!!busy}
                      items={choices.map(([value, label]) => ({ value, label }))}
                      value={config[key] ?? choices[0][0]}
                      onValueChange={(value) => value != null && update(key, value)}
                    />
                  )
                  return (
                    <Input
                      key={key} label={label} name={key} required={!optional}
                      type={key === "endpoint" ? "url" : "text"} disabled={!!busy}
                      value={config[key] ?? ""} onChange={(e) => update(key, e.target.value)}
                      description={key !== "endpoint" ? undefined : index.allow_local
                        ? "允许访问内网。仅填写可信的服务根地址。"
                        : "请填写可信的公网 HTTPS 地址，不含账号或密钥。"}
                    />
                  )
                })}
                <div className="dns-import-scope">
                  <Select<string>
                    label="导入范围" aria-label="导入范围" value={selective ? "only" : "all"}
                    items={{ all: "全部域名", only: "仅选定域名" }} disabled={!!busy}
                    onValueChange={(v) => { setSelective(v === "only"); setError("") }}
                  />
                  <Button
                    type="button" disabled={!!busy} loading={busy === "verify"}
                    onClick={(e) => e.currentTarget.form && void submit(e.currentTarget.form, true)}
                  >
                    {selective ? "获取域名" : "验证连接"}
                  </Button>
                </div>
                {selective ? (
                  <>
                    <p className="muted">
                      {account?.selection && !choices && !credentialsChanged
                        ? "已选 " + account.selection.length + " 个域名，获取域名后可调整。"
                        : "后续同步只导入勾选的域名。"}
                      {account && "取消勾选会移除本地信息和快照，不影响服务商。"}
                    </p>
                    {choices && <DnsZoneChecklist searchLabel="搜索可导入的域名" choices={choices} selected={picked} change={pick} disabled={!!busy} />}
                  </>
                ) : count !== undefined
                  ? <span role="status">验证成功，可访问 {count} 个域名</span>
                  : <p className="muted">保存时验证凭据，后续同步自动导入新域名。</p>}
                <p className="muted">新导入的域名会自动向公开注册局查询注册和到期时间。</p>
              </div>
            )}
            <Switch label="变更后推送通知" checked={send} onCheckedChange={setSend} disabled={!!busy} />
            {send && (
              <Select<string>
                label="通知通道" aria-label="通知通道" disabled={!!busy} value={channel}
                onValueChange={(v) => v && setChannel(v)}
                items={{
                  default: { label: "跟随默认通道（" + (primary?.name ?? "未设置") + "）", disabled: !channelReady(primary, channels) },
                  ...Object.fromEntries(channels.map((ch) => [
                    String(ch.id),
                    { label: ch.name + (channelReady(ch, channels) ? "" : "（不可用）"), disabled: !channelReady(ch, channels) },
                  ])),
                  ...(channel !== "default" && !selected ? { [channel]: { label: "原通道不可用", disabled: true } } : {}),
                }}
              />
            )}
            {unavailable && <p className="muted">请选择可用通道或群组，也可以先关闭通知。</p>}
            <Switch label="检查外部变更" checked={watch} onCheckedChange={setWatch} disabled={!!busy} />
            <p className="muted">开启后，系统约每 15 分钟检查一次已同步的域名。首次读取建立基准，之后发现的变化会记入变更记录。</p>
            <Alert text={error || (!spec ? "找不到此服务商，请刷新账号列表" : "")} />
          </form>
        </Dialog.Body>
        <Dialog.Actions dismissLabel="取消">
          <Dialog.Action
            type="submit" form="dns-account" disabled={!spec || unavailable || !!busy}
            loading={busy === "save"}
          >
            保存账号
          </Dialog.Action>
        </Dialog.Actions>
      </Dialog.Content>
    </Dialog.Root>
  )
}

export function RemoveAccount({ account, visibility, close, saved }: DialogProps & { account: DnsAccount }) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState("")
  async function remove() {
    if (busy) return
    setBusy(true)
    try {
      await api("dns/accounts/" + account.id, "DELETE", { revision: account.revision })
      notify("已移除账号")
      saved()
    } catch (e) {
      setError(reason(e))
      setBusy(false)
    }
  }
  return (
    <Dialog.Alert {...(visibility ?? { open: true })} onOpenChange={(v) => !v && close()} dismissDisabled={busy}>
      <Dialog.Content size="sm" closeLabel="关闭">
        <Dialog.Title>移除服务商账号</Dialog.Title>
        <Dialog.Body>
          <p className="body-text">将从 Gateway 移除「{account.name}」的绑定和本地快照。服务商上的域名和解析记录会保留。</p>
          <Alert text={error} />
        </Dialog.Body>
        <Dialog.Actions dismissLabel="取消">
          <Dialog.Action variant="destructive" loading={busy} onClick={() => void remove()}>确认移除</Dialog.Action>
        </Dialog.Actions>
      </Dialog.Content>
    </Dialog.Alert>
  )
}

interface GroupProps extends DialogProps {
  zone: DnsZone & { display?: string }
  account: string
  groups: string[]
  notifications?: boolean
  refreshed?: () => void
}

export function ZoneGroup({ zone, account, groups, visibility, close, saved, notifications, refreshed }: GroupProps) {
  const [queried, setDates] = useState<DnsZone>()
  const dates = queried ?? zone
  const [remind, setRemind] = useState(!!zone.expiry_notify)
  const [manual, setManual] = useState(false)
  const [checking, setChecking] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState("")

  async function lookup() {
    setChecking(true)
    setError("")
    try {
      const result = await api<DnsZone>("dns/zones/" + zone.id + "/registration", "POST")
      setDates(result)
      setManual(false)
      refreshed?.()
    } catch (e) {
      setError(reason(e))
    } finally {
      setChecking(false)
    }
  }

  async function submit(form: HTMLFormElement) {
    if (busy || checking) return
    try {
      const data = new FormData(form)
      const group = String(data.get("group") ?? "").trim()
      const remark = String(data.get("remark") ?? "").trim()
      const seconds = (key: string) => new Date(String(data.get(key))).getTime() / 1000
      const manualDates = manual ? {
        registered_at: data.get("registered") ? seconds("registered") : null,
        expires_at: seconds("expires"),
      } : undefined
      if (manualDates && (!Number.isInteger(manualDates.expires_at) ||
        (manualDates.registered_at != null && manualDates.registered_at >= manualDates.expires_at))) {
        return setError("请确认到期时间有效，且晚于注册时间")
      }
      setBusy(true)
      await api("dns/zones/" + zone.id, "PUT", {
        revision: zone.revision, group, dates: manualDates,
        remark: remark === (zone.remark ?? "") ? undefined : remark,
        expiry_notify: remind === !!zone.expiry_notify ? undefined : remind,
      })
      notify("已保存域名设置")
      saved()
    } catch (e) {
      setError(reason(e))
      setBusy(false)
    }
  }
  return (
    <Dialog.Root {...(visibility ?? { open: true })} onOpenChange={(v) => !v && close()} dismissDisabled={busy}>
      <Dialog.Content size="sm" closeLabel="关闭">
        <Dialog.Title>域名设置</Dialog.Title>
        <Dialog.Body>
          <form id="dns-group" className="fields dns-form" onSubmit={(e) => {
            e.preventDefault()
            void submit(e.currentTarget)
          }}>
            <p><strong>{zone.display ?? zone.name}</strong> · {account}</p>
            <Autocomplete
              label="分组名称" name="group" defaultValue={zone.group} items={groups}
              description="选择已有分组或输入新名称，留空移出分组。"
            >
              <Autocomplete.InputGroup maxLength={60} />
              <Autocomplete.Content className="dns-options">
                <Autocomplete.List>
                  {(group: string) => <Autocomplete.Item key={group} value={group}>{group}</Autocomplete.Item>}
                </Autocomplete.List>
              </Autocomplete.Content>
            </Autocomplete>
            <Input label="备注" name="remark" defaultValue={zone.remark} maxLength={200} placeholder="例如，官网与邮件（仅本地保存）" />
            <div className="dns-registration">
              <div className="inline-item between">
                <strong>注册信息</strong>
                <TextAction type="button" onClick={lookup} disabled={checking || busy || manual || dates.rdap_pending}>
                  {checking || dates.rdap_pending ? "查询中…" : dates.checked_at ? "刷新时间" : "查询时间"}
                </TextAction>
              </div>
              {!manual && !error && dates.rdap_error && <Alert text={dates.rdap_error} />}
              {manual ? (
                <>
                  <Input type="datetime-local" name="registered" step={1} label="注册时间（可选）"
                    defaultValue={dates.registered_at ? timestamp(dates.registered_at).replace(" ", "T") : ""} />
                  <Input type="datetime-local" name="expires" step={1} label="到期时间" required
                    defaultValue={dates.expires_at ? timestamp(dates.expires_at).replace(" ", "T") : ""} />
                </>
              ) : (
                <>
                  <p>注册时间 <span>{dates.registered_at ? timestamp(dates.registered_at) : "—"}</span></p>
                  <p>到期时间 <span>{dates.expires_at ? timestamp(dates.expires_at) : "—"}</span></p>
                </>
              )}
              <div className="inline-item between wrap-items">
                <small className="muted">{manual || dates.manual_dates
                  ? "手动填写后暂停自动刷新，查询到到期时间后恢复。"
                  : dates.checked_at ? "上次查询 " + timestamp(dates.checked_at) : "查询将向公开注册局发送域名。"}</small>
                <TextAction type="button" disabled={busy || checking}
                  onClick={() => { setManual(!manual); setError(""); if (manual && !dates.expires_at) setRemind(false) }}>
                  {manual ? "取消填写" : "手动填写"}
                </TextAction>
              </div>
            </div>
            <Switch
              label="到期提醒" checked={remind} onCheckedChange={setRemind}
              disabled={busy || checking || (!remind && (!notifications || (!manual && !dates.expires_at)))}
            />
            <p className="muted">{!notifications
              ? "请先开启服务商账号的变更通知，到期提醒将使用同一通道。"
              : !manual && !dates.expires_at ? "查询或填写到期时间后即可开启提醒。"
              : "到期前 30、7、1 天通过账号通知通道提醒。"}</p>
            <Alert text={error} />
          </form>
        </Dialog.Body>
        <Dialog.Actions dismissLabel="取消">
          <Dialog.Action type="submit" form="dns-group" loading={busy} disabled={checking}>保存设置</Dialog.Action>
        </Dialog.Actions>
      </Dialog.Content>
    </Dialog.Root>
  )
}
