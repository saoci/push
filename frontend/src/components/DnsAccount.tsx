import { useState } from "react"
import { Button, Input, LayerDialog as Dialog, Select, Switch } from "@cloudflare/kumo"
import { api, reason, type Channel } from "../api"
import { channelReady, type DnsAccount, type DnsIndex, type DnsZone } from "../dns"
import { Alert, notify } from "./Common"
import { SecretField } from "./Secrets"

interface DialogProps {
  close: () => void
  saved: () => void
}

interface AccountProps extends DialogProps {
  account?: DnsAccount
  index: DnsIndex
  channels: Channel[]
}

export function DnsAccountForm({ account, index, channels, close, saved }: AccountProps) {
  const [provider, choose] = useState(account?.provider ?? index.providers[0]?.key)
  const [config, setConfig] = useState(account?.config ?? {})
  const [cleared, clear] = useState<string[]>([])
  const [send, setSend] = useState(account?.notify ?? true)
  const [watch, setWatch] = useState(account?.watch ?? false)
  const [channel, setChannel] = useState(String(account?.channel_id ?? "default"))
  const [busy, setBusy] = useState<"verify" | "save">()
  const [error, setError] = useState("")
  const [count, setCount] = useState<number>()
  const spec = index.providers.find((p) => p.key === provider)
  const primary = channels.find((c) => c.is_default)
  const selected = channel === "default" ? primary : channels.find((c) => String(c.id) === channel)
  const unavailable = send && !channelReady(selected, channels)
  const moved = !!account && (account.config.endpoint ?? "") !== (config.endpoint ?? "").trim()

  function reset() {
    setError("")
    setCount(undefined)
  }

  function update(key: string, value: string) {
    reset()
    setConfig((config) => ({ ...config, [key]: value }))
  }

  async function submit(form: HTMLFormElement, verify: boolean) {
    if (busy || !spec) return
    reset()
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
        const result = await api<{ count: number }>("dns/accounts/verify", "POST", { ...credentials, id: account?.id })
        setCount(result.count)
      } else {
        await api(account ? "dns/accounts/" + account.id : "dns/accounts", account ? "PUT" : "POST", {
          ...credentials, name, notify: send, watch,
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
    <Dialog.Root open onOpenChange={(v) => !v && close()} dismissDisabled={!!busy}>
      <Dialog.Content size="lg" closeLabel="关闭">
        <Dialog.Title>{account ? "编辑服务商账号" : "添加服务商账号"}</Dialog.Title>
        <Dialog.Body>
          <form
            id="dns-account"
            autoComplete="off"
            className="fields"
            onSubmit={(e) => {
              e.preventDefault()
              void submit(e.currentTarget, false)
            }}
          >
            <div className="form-pair">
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
                <div className="inline-item wrap-items">
                  <Button
                    type="button" disabled={!!busy} loading={busy === "verify"}
                    onClick={(e) => e.currentTarget.form && void submit(e.currentTarget.form, true)}
                  >
                    验证连接
                  </Button>
                  {count !== undefined
                    ? <span role="status">验证成功，可访问 {count} 个域名</span>
                    : <span className="muted">保存时会验证凭据并同步域名。</span>}
                </div>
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

export function RemoveAccount({ account, close, saved }: DialogProps & { account: DnsAccount }) {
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
    <Dialog.Alert open onOpenChange={(v) => !v && close()} dismissDisabled={busy}>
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
}

export function ZoneGroup({ zone, account, groups, close, saved }: GroupProps) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState("")
  async function submit(form: HTMLFormElement) {
    if (busy) return
    setBusy(true)
    try {
      const group = String(new FormData(form).get("group") ?? "").trim()
      await api("dns/zones/" + zone.id, "PUT", { revision: zone.revision, group })
      notify("已保存分组")
      saved()
    } catch (e) {
      setError(reason(e))
      setBusy(false)
    }
  }
  return (
    <Dialog.Root open onOpenChange={(v) => !v && close()} dismissDisabled={busy}>
      <Dialog.Content size="sm" closeLabel="关闭">
        <Dialog.Title>设置分组</Dialog.Title>
        <Dialog.Body>
          <form id="dns-group" className="fields" onSubmit={(e) => {
            e.preventDefault()
            void submit(e.currentTarget)
          }}>
            <p>{zone.display ?? zone.name} · {account}</p>
            <Input
              label="分组名称" name="group" defaultValue={zone.group} list="dns-groups"
              maxLength={60} description="选择已有分组或输入新名称，留空移出分组。"
            />
            <datalist id="dns-groups">{groups.map((g) => <option value={g} key={g} />)}</datalist>
            <Alert text={error} />
          </form>
        </Dialog.Body>
        <Dialog.Actions dismissLabel="取消">
          <Dialog.Action type="submit" form="dns-group" loading={busy}>保存分组</Dialog.Action>
        </Dialog.Actions>
      </Dialog.Content>
    </Dialog.Root>
  )
}
