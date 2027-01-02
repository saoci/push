import { useState } from "react"
import { ArrowDown, ArrowUp, Plus, Trash } from "@phosphor-icons/react"
import { Button, ButtonGroup, Input, Select, Switch, Textarea, Checkbox } from "@cloudflare/kumo"
import { api, reason, type Channel, type Kind, type Member, type Config } from "../api"
import { Alert, ChannelName } from "./Common"
import { SecretField } from "./Secrets"
import { OutboundFields, outboundValues } from "./OutboundFields"

const hints: Partial<Record<Kind, string>> = {
  webhook: "接收 JSON 的 HTTP(S) 地址。默认用 POST，仅允许公网。",
  wecom: "企业微信群机器人的 Webhook 地址。",
  feishu: "飞书或 Lark 自定义机器人的 Webhook 地址。",
  dingtalk: "钉钉群机器人的 Webhook 地址。可选配加签密钥。",
  discord: "Discord 频道的 Webhook 地址。",
  telegram: "从 BotFather 获取。先给机器人发消息，再获取最近的会话。",
  websocket: "独立于推送令牌，用于客户端连接。请使用 24 至 256 位随机字符。",
  onebot: "填入 OneBot HTTP 服务的访问令牌（如有）。",
  smtp: "使用邮箱服务商提供的授权码或应用专用密码。",
  bark: "打开 Bark 复制设备的推送密钥。",
  tencent_alarm: "使用已开通 SendCustomAlarmMsg 的腾讯云账号。",
}
const credential: Partial<Record<Kind, string>> = {
  telegram: "Bot Token",
  websocket: "客户端连接密钥",
  bark: "设备密钥",
  onebot: "Access Token",
  smtp: "SMTP 授权码",
  wechat_test: "App Secret",
  wecom_app: "应用 Secret",
  feishu_app: "App Secret",
  tencent_alarm: "SecretKey",
}
const recipient: Partial<Record<Kind, [string, string]>> = {
  telegram: ["Chat ID", "会话 ID 或 @频道名"],
  smtp: ["收件邮箱", "多个地址用 | 分隔"],
  wechat_test: ["用户 OpenID", "测试号关注者的 OpenID"],
  wecom_app: ["接收成员", "成员账号用 | 分隔，或 @all"],
  feishu_app: ["接收目标", "例如 chat_id:oc_xxx 或 open_id:ou_xxx"],
  onebot: ["默认接收人", "QQ 号或 group_群号"],
  tencent_alarm: ["告警策略 ID", "例如 cm-xxxxxx"],
}
export function GroupFields({
  members,
  channels,
  onChange,
}: {
  members: Member[]
  channels: Channel[]
  onChange: (members: Member[]) => void
}) {
  const options = channels.filter((c) => c.kind !== "group")
  const [selected, select] = useState<string | null>(null)
  const active = options.find((c) => String(c.id) === selected)
  const acceptsRecipient = (ch: Channel) => !["inbox", "tencent_alarm", "bark"].includes(ch.kind)
  const canAdd = (ch: Channel) => acceptsRecipient(ch) || !members.some((m) => m.id === ch.id)
  const full = members.length >= 16
  const duplicate = new Set(members.map((m) => m.id + ":" + m.to)).size < members.length

  function move(index: number, step: number) {
    const next = [...members]
    const member = next.splice(index, 1)[0]
    next.splice(index + step, 0, member)
    onChange(next)
  }

  return (
    <fieldset>
      <legend>群组成员 · 已选 {members.length} / 16</legend>
      <div className="fields">
        <div className="member-picker">
          <Select<string>
            aria-label="选择成员通道"
            placeholder="选择通道"
            disabled={full}
            value={active ? selected : null}
            items={Object.fromEntries(options.map((ch) => [
              String(ch.id),
              {
                label: <ChannelName kind={ch.kind} name={ch.name + (!ch.enabled ? "（已停用）" : "")} />,
                disabled: !canAdd(ch),
              },
            ]))}
            onValueChange={select}
          />
          <Button
            type="button"
            icon={Plus}
            disabled={full || !active || !canAdd(active)}
            onClick={() => {
              if (!active || full || !canAdd(active)) return
              onChange([...members, { id: active.id, to: "" }])
              if (!acceptsRecipient(active)) select(null)
            }}
          >
            添加成员
          </Button>
        </div>
        <p className="muted">同一通道可添加多个不同接收人。按下方顺序用 | 指定群组接收人。</p>
        {members.map((m, index) => {
          const ch = options.find((c) => c.id === m.id)
          const label = index + 1 + " · " + (ch?.name ?? "通道不可用") + (ch && !ch.enabled ? "（已停用）" : "")
          return (
            <div key={index}>
              <div className="inline-item wrap-items between">
                {ch ? <ChannelName kind={ch.kind} name={label} /> : label}
                <ButtonGroup aria-label={"调整成员 " + label}>
                  <Button
                    type="button"
                    icon={ArrowUp}
                    title="上移"
                    aria-label={"上移 " + label}
                    variant="ghost"
                    shape="square"
                    disabled={index === 0}
                    onClick={() => move(index, -1)}
                  />
                  <Button
                    type="button"
                    icon={ArrowDown}
                    title="下移"
                    aria-label={"下移 " + label}
                    variant="ghost"
                    shape="square"
                    disabled={index + 1 === members.length}
                    onClick={() => move(index, 1)}
                  />
                  <Button
                    type="button"
                    icon={Trash}
                    title="移除成员"
                    aria-label={"移除 " + label}
                    variant="ghost"
                    shape="square"
                    onClick={() => onChange(members.filter((_, i) => i !== index))}
                  />
                </ButtonGroup>
              </div>
              {ch && acceptsRecipient(ch) && (
                <Input
                  aria-label={label + " 接收人"}
                  value={m.to}
                  maxLength={1024}
                  placeholder={ch.kind === "webhook" ? "出站模板需引用 $to" : "接收人，留空使用通道默认值"}
                  onChange={(e) =>
                    onChange(members.map((v, i) => (i === index ? { ...m, to: e.target.value } : v)))
                  }
                />
              )}
            </div>
          )
        })}
        {duplicate && <Alert text="同一通道存在重复目标，请填写不同的接收人或移除多余成员。" />}
      </div>
    </fieldset>
  )
}

function TelegramPicker({ pick }: { pick: (value: string) => void }) {
  const [chats, setChats] = useState<Record<string, string>>({})
  const [busy, loading] = useState(false)
  const [error, setError] = useState("")
  async function load(form: HTMLFormElement | null) {
    if (!form) return
    const token = String(new FormData(form).get("secret") ?? "").trim()
    if (!token) return setError("请先输入 Bot Token")
    loading(true)
    setError("")
    setChats({})
    try {
      const items = await api<Record<string, string>>("telegram/chats", "POST", { token })
      const ids = Object.keys(items)
      if (ids.length === 0) return setError("未找到会话，请先给机器人发送一条消息")
      if (ids.length === 1) pick(ids[0])
      setChats(items)
    } catch (e) {
      setError(reason(e))
    } finally {
      loading(false)
    }
  }
  return (
    <>
      <div className="inline-item wrap-items">
        <Button type="button" loading={busy} onClick={(e) => void load(e.currentTarget.form)}>
          获取会话 ID
        </Button>
        {Object.entries(chats).map(([id, name]) => (
          <Button type="button" variant="ghost" key={id} onClick={() => pick(id)}>
            {name} · {id}
          </Button>
        ))}
      </div>
      <Alert text={error} />
    </>
  )
}

type Props = { kind: Kind; editing?: Channel }
export function ChannelFields({ kind, editing }: Props) {
  const cfg = editing?.config
  const [target, setTarget] = useState("")
  const [tls, setTls] = useState(cfg?.tls || "tls")
  const [client, setClient] = useState(cfg?.client || "app")
  const [port, setPort] = useState(String(cfg?.port || 465))
  const [check, setCheck] = useState(!!cfg?.receipt)
  const [removeSign, clearSign] = useState(false)
  const [removeSecret, clearSecret] = useState(false)
  const dest = recipient[kind]
  const keep = editing ? "留空保留原配置" : ""
  const field = (
    key: "server" | "username" | "from" | "app_id" | "agent_id" | "template_id" | "region",
    label: string,
    placeholder = "",
    required = true,
  ) => (
    <Input
      key={key}
      name={key}
      label={label}
      defaultValue={cfg?.[key]}
      required={required}
      maxLength={512}
      placeholder={placeholder}
    />
  )
  if (kind === "group" || kind === "inbox") return null
  return (
    <>
      {kind === "smtp" && (
        <>
          {field("server", "SMTP 服务器", "smtp.example.org")}
          <div className="form-pair">
            <Select<string>
              name="tls"
              label="连接方式"
              value={tls}
              items={{ tls: "TLS", starttls: "STARTTLS", plain: "本机匿名中继" }}
              onValueChange={(v) => {
                if (v) {
                  setTls(v)
                  setPort(v === "tls" ? "465" : v === "starttls" ? "587" : "25")
                }
              }}
            />
            <Input
              label="端口"
              name="port"
              type="number"
              min={1}
              max={65535}
              value={port}
              onChange={(e) => setPort(e.target.value)}
              required
            />
          </div>
          {field("from", "发件邮箱", "gateway@example.org")}
          {tls !== "plain" && !removeSecret && field("username", "SMTP 账号", "匿名中继可留空", false)}
          {tls === "plain" && (
            <p className="muted">仅允许本机回环地址的无密码中继，并需启用 ALLOW_LOCAL_WEBHOOKS。</p>
          )}
        </>
      )}
      {kind === "bark" && field("server", "Bark 服务地址", "默认 https://api.day.app", false)}
      {kind === "onebot" && field("server", "OneBot HTTP 地址", "填写服务根地址，不含 /send_msg")}
      {["wechat_test", "wecom_app", "feishu_app", "tencent_alarm"].includes(kind) &&
        field(
          "app_id",
          kind === "tencent_alarm" ? "SecretId" : kind === "wecom_app" ? "企业 ID" : "App ID",
        )}
      {kind === "wechat_test" && field("template_id", "模板 ID")}
      {kind === "wecom_app" && (
        <>
          {field("agent_id", "应用 Agent ID")}
          <Select<string>
            name="client"
            label="客户端"
            items={{ app: "企业微信", wechat: "微信插件" }}
            value={client}
            onValueChange={(v) => v && setClient(v)}
          />
        </>
      )}
      {kind === "tencent_alarm" && field("region", "地域", "例如 ap-shanghai")}
      {!(kind === "smtp" && tls === "plain") && (
        <SecretField
          name="secret"
          label={credential[kind] ?? "Webhook URL"}
          autoComplete="new-password"
          maxLength={2048}
          disabled={removeSecret}
          description={hints[kind]}
          placeholder={keep || "请输入"}
          required={!editing && !["smtp", "onebot"].includes(kind)}
        />
      )}
      {editing && (kind === "onebot" || (kind === "smtp" && tls !== "plain")) && (
        <Checkbox
          name="clearSecret"
          label={kind === "smtp" ? "移除 SMTP 账号和授权码，使用匿名中继" : "移除当前 Access Token"}
          checked={removeSecret}
          onCheckedChange={clearSecret}
        />
      )}
      {(kind === "feishu" || kind === "dingtalk") && (
        <>
          <SecretField
            label="签名密钥（选填）"
            name="sign"
            autoComplete="new-password"
            disabled={removeSign}
            placeholder={editing?.signed ? "已配置，留空保留" : "机器人启用加签后填写"}
          />
          {editing?.signed && (
            <Checkbox
              name="clearSign"
              label="移除当前签名密钥"
              checked={removeSign}
              onCheckedChange={clearSign}
            />
          )}
        </>
      )}
      {dest && (
        <Input
          name="target"
          label={dest[0]}
          placeholder={keep || dest[1]}
          description={editing ? dest[1] : undefined}
          required={!editing}
          value={target}
          onChange={(e) => setTarget(e.target.value)}
        />
      )}
      {kind === "telegram" && <TelegramPicker pick={setTarget} />}
      {kind === "webhook" && (
        <Textarea
          rows={4}
          name="template"
          label="JSON 请求体模板（选填）"
          description="可用 $title、$description、$content、$url、$to、$channel、$uuid。留空发送默认 JSON，$$ 表示 $。"
          defaultValue={cfg?.template ? JSON.stringify(cfg.template, null, 2) : ""}
          placeholder={'{"text":"$title · $content"}'}
        />
      )}
      {kind === "webhook" && (
        <>
          <OutboundFields current={cfg?.http} />
          <Switch
            label="校验业务回执"
            checked={check}
            onCheckedChange={setCheck}
          />
          {check ? (
            <>
              <Input
                name="receiptPath"
                label="成功字段"
                required
                defaultValue={cfg?.receipt?.path ?? "success"}
                description="支持点分路径和 JSON Pointer，如 data.code 或 /data/code。"
              />
              <Input
                name="receiptValue"
                label="成功值"
                required
                defaultValue={JSON.stringify(cfg?.receipt?.equals ?? true)}
                description={'填写 JSON 值，例如 true、0 或 "ok"。字段缺失或类型变化会标为结果未知。'}
              />
              <Input
                name="receiptError"
                label="错误码或错误信息字段（选填）"
                defaultValue={cfg?.receipt?.error_path}
                placeholder="例如 error.code"
                description="只记录数字错误码或脱敏提示，不保存完整回执。"
              />
            </>
          ) : (
            <p className="muted">默认收到 HTTP 2xx 即视为成功。对方通过 JSON 返回业务状态时请开启校验。</p>
          )}
        </>
      )}
    </>
  )
}

export function channelValues(form: HTMLFormElement, kind: Kind, members: Member[], enabled: boolean) {
  const data = new FormData(form)
  const read = (name: string) => String(data.get(name) ?? "").trim()
  let template: unknown = null
  if (read("template")) {
    try {
      template = JSON.parse(read("template"))
    } catch {
      throw new Error("请求体模板需要合法的 JSON")
    }
    if (!template || Array.isArray(template) || typeof template !== "object")
      throw new Error("请使用 JSON 对象作为请求体模板")
  }
  let receipt: Config["receipt"] = null
  if (data.has("receiptPath")) {
    let equals: unknown
    try {
      equals = JSON.parse(read("receiptValue"))
    } catch {
      throw new Error('成功值需要合法的 JSON，例如 true、0 或 "ok"')
    }
    if (typeof equals !== "boolean" && typeof equals !== "string" && typeof equals !== "number")
      throw new Error("成功值仅支持布尔值、数字和字符串")
    if (typeof equals === "number" && (!Number.isFinite(equals) || (Number.isInteger(equals) && !Number.isSafeInteger(equals))))
      throw new Error("成功值超过可精确表示的数字范围，请检查目标服务的回执格式")
    receipt = { path: read("receiptPath"), equals, error_path: read("receiptError") }
  }
  const config = {
    http: kind === "webhook" ? outboundValues(data) : null,
    receipt,
    server: read("server"),
    port: Number(read("port")),
    tls: read("tls"),
    username: read("username"),
    from: read("from"),
    app_id: read("app_id"),
    agent_id: read("agent_id"),
    template_id: read("template_id"),
    region: read("region"),
    client: read("client"),
    template,
  }
  return {
    name: read("name"),
    kind,
    enabled,
    note: read("note"),
    members: kind === "group" ? members : [],
    config,
    secret: kind === "smtp" ? String(data.get("secret") ?? "") : read("secret"),
    clear_secret: data.has("clearSecret") || (kind === "smtp" && config.tls === "plain"),
    target: read("target"),
    signing_key: data.has("clearSign") ? "" : read("sign") || undefined,
  }
}
