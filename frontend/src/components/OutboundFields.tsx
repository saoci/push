import { useRef, useState } from "react"
import { Button, Input, Select } from "@cloudflare/kumo"
import { Plus, Trash } from "@phosphor-icons/react"
import type { Config } from "../api"

type Http = NonNullable<Config["http"]>
type Mode = NonNullable<Http["auth"]>["kind"]
const methods = { POST: "POST", PUT: "PUT", PATCH: "PATCH" }
const modes = { none: "无认证", basic: "Basic · 账号和密码", bearer: "Bearer · 令牌" }

export function OutboundFields({ current }: { current?: Http | null }) {
  const [method, setMethod] = useState<Http["method"]>(current?.method ?? "POST")
  const [mode, setMode] = useState<Mode>(current?.auth?.kind ?? "none")
  const [headers, setHeaders] = useState(() =>
    (current?.headers ?? []).map(({ name }, id) => ({ name, id })),
  )
  const nextId = useRef(headers.length)
  const kept = current?.auth?.kind === mode ? "已配置，留空保留" : ""
  const protectedValues = (current?.auth && current.auth.kind !== "none") || current?.headers?.length

  return (
    <details className="extra">
      <summary>请求方法、认证和请求头</summary>
      <div className="fields">
        {current && <input type="hidden" name="httpConfigured" value="1" />}
        <div className="form-pair">
          <Select<Http["method"]>
            name="httpMethod"
            label="请求方法"
            value={method}
            items={methods}
            onValueChange={(value) => value && setMethod(value)}
          />
          <Input
            label="超时秒数"
            name="httpTimeout"
            type="number"
            min={1}
            max={30}
            required
            defaultValue={current?.timeout_seconds ?? 12}
          />
        </div>
        <Select<Mode>
          label="认证方式"
          name="httpAuth"
          value={mode}
          items={modes}
          onValueChange={(value) => value && setMode(value)}
        />
        {mode === "basic" && (
          <div className="form-pair">
            <Input
              label="Basic 账号"
              name="httpUsername"
              autoComplete="off"
              passwordManagerIgnore
              maxLength={256}
              placeholder={kept || "不含冒号"}
            />
            <Input
              label="Basic 密码"
              name="httpPassword"
              type="password"
              autoComplete="new-password"
              passwordManagerIgnore
              maxLength={2048}
              placeholder={kept || "请输入密码"}
            />
          </div>
        )}
        {mode === "bearer" && (
          <Input
            label="Bearer 令牌"
            name="httpBearer"
            type="password"
            autoComplete="new-password"
            passwordManagerIgnore
            maxLength={2048}
            placeholder={kept || "仅填写令牌，不含 Bearer 前缀"}
          />
        )}
        <fieldset>
          <legend>自定义请求头 · {headers.length} / 16</legend>
          <div className="fields">
            {headers.map((header, index) => (
              <div key={header.id} className="inline-item">
                <div className="form-pair" style={{ flex: 1, minWidth: 0 }}>
                  <Input
                    label={"名称 " + (index + 1)}
                    name="httpHeaderName"
                    autoComplete="off"
                    maxLength={64}
                    defaultValue={header.name}
                    placeholder="X-API-Key"
                  />
                  <Input
                    label={"值 " + (index + 1)}
                    name="httpHeaderValue"
                    type="password"
                    autoComplete="new-password"
                    passwordManagerIgnore
                    maxLength={2048}
                    placeholder={header.name ? "同名留空保留" : "请输入请求头值"}
                  />
                </div>
                <Button
                  type="button"
                  shape="square"
                  variant="ghost"
                  icon={Trash}
                  title="移除请求头"
                  aria-label={"移除请求头 " + (index + 1)}
                  onClick={() => setHeaders(headers.filter((item) => item.id !== header.id))}
                />
              </div>
            ))}
            <div>
              <Button
                type="button"
                icon={Plus}
                disabled={headers.length >= 16}
                onClick={() => setHeaders([...headers, { id: nextId.current++, name: "" }])}
              >
                添加请求头
              </Button>
            </div>
          </div>
        </fieldset>
        <p className="muted">
          认证和自定义请求头请使用 HTTPS。请求体始终是 JSON，Host、Content-Type 和 Authorization 等由系统设置。
        </p>
        {!!protectedValues && (
          <p className="muted">
            凭据和同名请求头值留空保留。选择「无认证」或移除请求头后，保存时会清除对应值。
            更改地址需重新填写或移除所有凭据，更改 Basic 账号需填写密码。
          </p>
        )}
      </div>
    </details>
  )
}

export function outboundValues(data: FormData) {
  const get = (name: string) => String(data.get(name) ?? "")
  const method = get("httpMethod") || "POST"
  const timeout = Number(get("httpTimeout"))
  const kind = get("httpAuth") || "none"
  const auth =
    kind === "basic"
      ? { kind, username: get("httpUsername"), password: get("httpPassword") }
      : kind === "bearer"
        ? { kind, token: get("httpBearer").trim() }
        : { kind }
  const values = data.getAll("httpHeaderValue")
  const seen = new Set<string>()
  const headers = data.getAll("httpHeaderName").map((raw, index) => {
    const name = String(raw).trim()
    if (!name) throw new Error("请填写请求头名称或移除空行")
    if (seen.has(name.toLowerCase())) throw new Error("自定义请求头名称不能重复")
    seen.add(name.toLowerCase())
    return { name, value: String(values[index] ?? "") }
  })
  if (!data.has("httpConfigured") && method === "POST" && timeout === 12 && kind === "none" && !headers.length)
    return null
  return { method, timeout_seconds: timeout, auth, headers }
}
