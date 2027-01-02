import { useMemo, useState } from "react"
import { LayerDialog as Dialog, Tabs } from "@cloudflare/kumo"
import { api, reason } from "../api"
import type { DialogVisibility } from "../hooks/useDialogState"
import type { DnsDomain } from "../dns"
import { Alert, notify } from "./Common"
import { DnsZoneChecklist } from "./DnsZoneChecklist"

interface Props {
  zones: DnsDomain[]
  visibility?: DialogVisibility
  close: () => void
  saved: () => void
}

function status(zone: DnsDomain) {
  if (zone.expiry_notify) return zone.account.notify ? "已开启" : "已暂停"
  if (!zone.account.notify) return "账号通知已关"
  if (!zone.expires_at) return "无到期时间"
  return "已关闭"
}

export function DnsExpiry({ zones, visibility, close, saved }: Props) {
  const [enable, setEnable] = useState(true)
  const [selected, select] = useState(() => new Set(zones.map((z) => String(z.id))))
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState("")
  const choices = useMemo(() => zones.map((z) => ({
    key: String(z.id), name: z.label, status: status(z),
  })), [zones])
  const changed = zones.filter((z) => selected.has(String(z.id)) && !!z.expiry_notify !== enable)
  const targets = enable ? changed.filter((z) => z.account.notify && z.expires_at) : changed
  const unavailable = changed.length - targets.length
  const action = enable ? "开启" : "关闭"

  async function submit() {
    if (busy || !targets.length) return
    setBusy(true)
    setError("")
    let updated = 0
    try {
      for (let i = 0; i < targets.length; i += 10000) {
        const result = await api<{ updated: number }>("dns/zones/expiry-notify", "PUT", {
          enabled: enable,
          zones: targets.slice(i, i + 10000).map((z) => ({
            id: z.id, revision: z.revision, account_revision: z.account.revision,
          })),
        })
        updated += result.updated
      }
      notify("已" + action + " " + updated + " 个域名的到期提醒",
        updated < targets.length ? "部分域名或账号已变化，已跳过。请核对最新列表。" : undefined)
      saved()
    } catch (e) {
      if (updated) {
        notify("批量设置中断，已更新 " + updated + " 个域名", reason(e) + " 请核对最新列表后重试。")
        saved()
        return
      }
      setError(reason(e))
      setBusy(false)
    }
  }

  return (
    <Dialog.Root {...(visibility ?? { open: true })} onOpenChange={(v) => !v && close()} dismissDisabled={busy}>
      <Dialog.Content size="sm" closeLabel="关闭">
        <Dialog.Title>批量设置到期提醒</Dialog.Title>
        <Dialog.Body>
          <div className="fields dns-expiry">
            <Tabs
              aria-label="提醒操作" variant="segmented" value={enable ? "on" : "off"}
              tabs={[
                { value: "on", label: "开启提醒", disabled: busy },
                { value: "off", label: "关闭提醒", disabled: busy },
              ]}
              listClassName="dns-expiry-tabs" onValueChange={(v) => { setEnable(v === "on"); setError("") }}
            />
            <p className="muted">{enable
              ? "到期前 30、7、1 天通过各自的账号通知通道提醒。"
              : "关闭所选域名的到期提醒，保留日期和账号通知设置。"}</p>
            <DnsZoneChecklist searchLabel="搜索域名或账号" choices={choices} selected={selected} change={select} disabled={busy} />
            <div className="muted" role="status">
              <p>{!selected.size ? "请选择域名。" : "已选 " + selected.size + " 个域名，将" + action + " " + targets.length + " 个提醒。"}</p>
              {unavailable > 0 && <p>{unavailable} 个域名缺少到期时间或未开启账号通知，将跳过。</p>}
            </div>
            <Alert text={error} />
          </div>
        </Dialog.Body>
        <Dialog.Actions dismissLabel="取消">
          <Dialog.Action disabled={!targets.length || busy} loading={busy} onClick={submit}>
            {"确认" + action}
          </Dialog.Action>
        </Dialog.Actions>
      </Dialog.Content>
    </Dialog.Root>
  )
}
