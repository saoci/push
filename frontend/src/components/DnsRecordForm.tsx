import { useEffect, useRef, useState } from "react"
import { Button, Input, LayerDialog as Dialog, Select, Switch, Textarea } from "@cloudflare/kumo"
import { api, ApiError, reason, UnconfirmedRequest } from "../api"
import type { DialogVisibility } from "../hooks/useDialogState"
import {
  changed, changeLimit, isAddress, operation, type DnsDiff, type DnsDomain,
  type DnsListing, type DnsRecord, type DnsResult,
} from "../dns"
import { Alert } from "./Common"
import { RecordDiff } from "./DnsControls"

const titles = {
  create: "添加记录", update: "编辑记录", copy: "复制为新记录",
  toggle: "更改启停状态", delete: "删除记录", replace: "批量修改 IP",
}

export interface EditRecords {
  mode: keyof typeof titles
  records: DnsRecord[]
  snapshot: DnsListing
}

interface Props {
  zone: DnsDomain
  edit: EditRecords
  blocked: boolean
  visibility?: DialogVisibility
  close: () => void
  reload: () => void
  done: (result: DnsResult | string) => void
}

const scopeText = {
  record: "按单条记录提交",
  rrset: "按记录集提交。同组记录可能共用 TTL 等设置",
  zone: "按整个域名提交。服务商会写回完整区域配置",
}

function initial(zone: DnsDomain, { mode, records, snapshot }: EditRecords): DnsRecord {
  if (mode === "copy") return { ...records[0], id: "", enabled: true }
  if (records.length) return records[0]
  const spec = zone.provider
  const ttl = spec.auto_ttl && (snapshot.min_ttl === 0 || spec.key === "cloudflare") ? 0 : Math.max(snapshot.min_ttl, 600)
  return {
    name: "@", type: spec.types[0], value: "", id: "",
    ttl: spec.scope === "zone" ? snapshot.records[0]?.ttl ?? ttl : ttl,
    priority: null, weight: null, line: snapshot.lines[0]?.id ?? "",
    remark: "", enabled: true, readonly: false, proxied: false,
  }
}

function directChanges({ mode, records }: EditRecords) {
  if (mode === "delete") return records.map((before) => ({ before, after: null }))
  if (mode === "toggle") return records.map((before) => ({ before, after: { ...before, enabled: !before.enabled } }))
}

function hint(type: string) {
  if (type === "SRV") return "依次填写优先级、权重、端口和目标主机，用空格分隔。"
  if (type === "CAA") return '示例：0 issue "letsencrypt.org"'
  if (type === "MX") return "填写邮件服务器主机名，优先级单独填写。"
  if (type === "TXT") return "直接填写文本，保留空格。"
  return type === "A" ? "填写 IPv4 地址。" : type === "AAAA" ? "填写 IPv6 地址。" : undefined
}

export function DnsRecordForm({ zone, edit, visibility, close, done, blocked, reload }: Props) {
  const { mode, snapshot, records } = edit
  const { provider } = zone
  const [record, setRecord] = useState(() => initial(zone, edit))
  const [value, setValue] = useState(mode === "replace" ? "" : record.value)
  const [ttl, setTtl] = useState(String(record.ttl || Math.max(snapshot.min_ttl, 600)))
  const [auto, setAuto] = useState(record.ttl === 0)
  const [priority, setPriority] = useState(String(record.priority ?? 10))
  const [weight, setWeight] = useState(String(record.weight ?? ""))
  const [details, preview] = useState<DnsDiff[] | undefined>(() => directChanges(edit))
  const [error, setError] = useState("")
  const [conflict, setConflict] = useState(false)
  const [busy, setBusy] = useState(false)
  const submitting = useRef(false)
  const summary = useRef<HTMLDivElement>(null)
  const direct = mode === "toggle" || mode === "delete"
  const updating = mode === "update"
  const west = updating && provider.key === "west"
  const routed = ["A", "AAAA", "CNAME"].includes(record.type)
  const canProxy = provider.proxy && routed
  const proxied = canProxy && record.proxied
  const esaProxy = provider.key === "aliyunesa" && proxied
  const fixedTtl = esaProxy && updating && records[0].proxied ? records[0].ttl : 0
  const autoOnly = (provider.auto_ttl && !snapshot.min_ttl)
    || (provider.key === "cloudflare" && proxied) || (esaProxy && !fixedTtl)
  const useAuto = !fixedTtl && (auto || autoOnly)
  const remarkLimit = provider.key === "huoshan" ? 16 : provider.key === "baidu" ? 255 : 500
  const supportsWeight = provider.weight
    && !(provider.key === "bt" && record.type === "MX")
    && !(["dnsla", "jdcloud", "tencenteo"].includes(provider.key) && !routed)
    && !(provider.key === "aliyun" && (!updating || record.weight == null))
    && !(provider.key === "qingcloud" && (!["A", "CNAME"].includes(record.type) || (updating && record.weight == null)))
  const sharedTtl = provider.scope === "zone" && snapshot.records.length > (updating ? 1 : 0)
  const minimum = Math.max(1, snapshot.min_ttl)
  const toggle = mode === "toggle" ? (record.enabled ? "停用记录" : "启用记录") : ""
  const title = toggle || titles[mode]
  const dangerous = mode === "delete" || (mode === "toggle" && record.enabled)
  const lines = snapshot.lines.map((l) => ({ label: l.name, value: "id:" + l.id }))
  if (lines.length && !snapshot.lines.some((l) => l.id === record.line)) {
    lines.push({ label: record.line || "默认", value: "id:" + record.line })
  }
  useEffect(() => {
    if (details) {
      summary.current?.focus({ preventScroll: true })
      summary.current?.scrollIntoView?.({ block: "start" })
    }
  }, [details])

  function review() {
    setError("")
    const address = value.trim()
    if (["A", "AAAA"].includes(record.type) && !isAddress(address, record.type)) {
      return setError("请填写有效的 " + (record.type === "A" ? "IPv4" : "IPv6") + " 地址")
    }
    let changes: DnsDiff[]
    if (mode === "replace") {
      changes = records.map((before) => ({ before, after: { ...before, value: address } }))
    } else {
      const before = mode === "update" ? records[0] : null
      const after = {
        ...record,
        name: record.name.trim().toLowerCase(),
        value: ["TXT", "SPF"].includes(record.type) ? value : address,
        proxied: provider.proxy ? proxied : before?.proxied ?? false,
        ttl: useAuto ? 0 : fixedTtl || Number(ttl),
        priority: record.type === "MX" ? Number(priority) : null,
        weight: !provider.weight ? before?.weight ?? null : supportsWeight && weight !== "" ? Number(weight) : null,
        remark: provider.remark ? record.remark : before?.remark ?? "",
      }
      if (!after.name || !after.value) return setError("请填写主机记录和记录值")
      if (new TextEncoder().encode(after.value).length > 8192) return setError("记录值最多 8192 字节")
      changes = [{ before, after }]
    }
    changes = changes.filter(changed)
    if (!changes.length) return setError("记录没有变化，请检查输入。")
    if (changes.length > changeLimit) return setError("一次最多提交 " + changeLimit + " 条变更")
    preview(changes)
  }

  async function submit() {
    if (!details || submitting.current || blocked || conflict) return
    const request = { version: snapshot.version, changes: details.map(operation) }
    if (new TextEncoder().encode(JSON.stringify(request)).length > 256 * 1024) {
      return setError("本次变更超过 256 KiB，请减少记录数量后分批提交。")
    }
    submitting.current = true
    setBusy(true)
    setError("")
    try {
      const result = await api<DnsResult>("dns/zones/" + zone.id + "/changes", "POST", request)
      if (!result || !["success", "failed", "partial", "unknown"].includes(result.status)
        || result.total !== details.length || !Number.isInteger(result.completed)
        || result.completed < 0 || result.completed > result.total) {
        throw new UnconfirmedRequest("未收到有效的变更结果")
      }
      done(result)
    } catch (e) {
      if (e instanceof ApiError && e.status === 409) {
        // Keep the reviewed values for copying but never rebase a write on a
        // version the operator did not see. The new list opens behind this dialog.
        setConflict(true)
        setError(reason(e) + "。本次未写入，可复制上面的内容后关闭。")
        reload()
      } else if (e instanceof ApiError && (e.status === 400 || e.status === 413)) {
        setError(reason(e))
        submitting.current = false
      } else {
        done((e instanceof UnconfirmedRequest ? "提交结果未确认，请核对变更记录和服务商当前解析。" : "") + reason(e))
      }
    } finally {
      setBusy(false)
    }
  }

  const Root = dangerous ? Dialog.Alert : Dialog.Root
  return (
    <Root {...(visibility ?? { open: true })} onOpenChange={(v) => !v && close()} dismissDisabled={busy}>
      <Dialog.Content size="lg" closeLabel="关闭">
        <Dialog.Title>{details ? "确认" + title : title}</Dialog.Title>
        <Dialog.Body>
          <div
            className={details ? "fields dns-review" : "fields"}
            tabIndex={details ? -1 : undefined}
            ref={summary}
          >
            <div className="dns-record-zone">
              <strong>{zone.display}</strong>
              <p className="muted">{provider.name} · {zone.account.name}</p>
            </div>
            {details ? (
              <div className="fields">
                <p>{scopeText[provider.scope]} · 共 {details.length} 条变更</p>
                {provider.key === "spaceship" && (updating || mode === "replace") && (
                  <p className="muted">修改记录值时先添加新记录，再删除旧记录。若中途失败，两条记录可能同时保留。</p>
                )}
                {details.length > 1 && (
                  <p>逐条执行，遇到失败或结果未知时停止。已完成的操作会保留。</p>
                )}
                {mode === "delete" && <p className="dns-error">将从服务商删除以下解析记录，可能影响域名访问。</p>}
                {!direct && !conflict && (
                  <div>
                    <Button disabled={busy} onClick={() => { preview(undefined); setError("") }}>返回修改</Button>
                  </div>
                )}
                <RecordDiff details={details} lines={snapshot.lines} />
              </div>
            ) : (
              <form id="dns-record" className="fields dns-form" onSubmit={(e) => {
                e.preventDefault()
                review()
              }}>
                {mode === "replace" ? (
                  <Input
                    label={record.type === "A" ? "新的 IPv4 地址" : "新的 IPv6 地址"}
                    name="value" required value={value} onChange={(e) => setValue(e.target.value)}
                    description={"选中 " + records.length + " 条 " + record.type + " 记录。仅替换不同的 IP，其余设置保留。"}
                  />
                ) : (
                  <>
                    <div className="dns-form-row">
                      <Input
                        name="name" label="主机记录" required autoComplete="off"
                        disabled={west || (updating && provider.key === "aliyunesa")}
                        value={record.name} onChange={(e) => setRecord({ ...record, name: e.target.value })}
                        description="根域名填 @，子域名填前缀"
                      />
                      <Select<string>
                        label="记录类型" aria-label="记录类型" value={record.type}
                        disabled={west || (updating && ["namesilo", "technitium"].includes(provider.key))}
                        items={provider.types.map((t) => ({ value: t, label: t }))}
                        onValueChange={(type) => {
                          if (!type) return
                          setRecord({ ...record, type, proxied: record.proxied && ["A", "AAAA", "CNAME"].includes(type) })
                        }}
                      />
                    </div>
                    <Textarea
                      name="value" label="记录值" required rows={["A", "AAAA"].includes(record.type) ? 1 : 2}
                      value={value} onChange={(e) => setValue(e.target.value)}
                      description={hint(record.type)} spellCheck={false} maxLength={8192}
                    />
                    {canProxy && (
                      <Switch
                        label="开启代理" checked={proxied} onCheckedChange={(v) => setRecord({ ...record, proxied: v })}
                      />
                    )}
                    {provider.auto_ttl && (
                      <Switch label="自动 TTL" checked={useAuto} disabled={autoOnly || !!fixedTtl} onCheckedChange={setAuto} />
                    )}
                    <div className="dns-form-row">
                      {!!lines.length && (
                        <Select<string>
                          label="线路" aria-label="线路" items={lines} value={"id:" + record.line}
                          disabled={west || (updating && provider.key === "baidu")}
                          onValueChange={(v) => v && setRecord({ ...record, line: v.slice(3) })}
                        />
                      )}
                      {!useAuto && (
                        <Input
                          name="ttl" label="TTL（秒）" type="number" required min={minimum} step={1}
                          value={fixedTtl || ttl} onChange={(e) => setTtl(e.target.value)} disabled={sharedTtl || !!fixedTtl}
                          description={fixedTtl ? "代理由服务商管理 TTL" : sharedTtl ? "与当前域名的其他记录共用" : "最低 " + minimum + " 秒"}
                        />
                      )}
                      {record.type === "MX" && (
                        <Input
                          name="priority" label="MX 优先级" required type="number" min={0} max={65535} step={1}
                          value={priority} onChange={(e) => setPriority(e.target.value)} disabled={west}
                        />
                      )}
                      {supportsWeight && (
                        <Input
                          name="weight" label="权重" type="number" min={0} step={1}
                          value={weight} onChange={(e) => setWeight(e.target.value)}
                        />
                      )}
                    </div>
                    {provider.remark && (
                      <Input
                        name="remark" label="备注" value={record.remark} maxLength={remarkLimit}
                        onChange={(e) => setRecord({ ...record, remark: e.target.value })}
                      />
                    )}
                    {provider.note && <p className="muted">{provider.note}</p>}
                  </>
                )}
              </form>
            )}
            <Alert text={error || (blocked && !busy ? "记录已刷新或暂时不可写。请关闭后重新核对。" : "")} />
          </div>
        </Dialog.Body>
        <Dialog.Actions dismissLabel={conflict ? "关闭" : "取消"}>
          {details ? (
            <Dialog.Action
              type="button" loading={busy} disabled={busy || blocked || conflict}
              variant={dangerous ? "destructive" : "primary"} onClick={() => void submit()}
            >
              {mode === "delete" ? "确认删除" : toggle || "提交变更"}
            </Dialog.Action>
          ) : (
            <Dialog.Action type="submit" form="dns-record" disabled={blocked}>预览变更</Dialog.Action>
          )}
        </Dialog.Actions>
      </Dialog.Content>
    </Root>
  )
}
