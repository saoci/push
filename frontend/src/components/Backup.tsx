import { useState } from "react"
import { Button, Input, LayerCard, LayerDialog as Dialog } from "@cloudflare/kumo"
import { DownloadSimple, UploadSimple } from "@phosphor-icons/react"
import { api, reason } from "../api"
import { Alert } from "./Common"
import { CopyValue } from "./Secrets"

interface Envelope {
  header: { format: string; version: number }
  ciphertext: string
}
interface Summary {
  channels: string[]
  groups: string[]
  webhooks: string[]
  templates: string[]
  follows_default: string[]
  default_channel: string
  conflicts: string[]
  disabled_hooks: string[]
}
interface Review {
  summary: Summary
  confirmation: string | null
  imported: boolean
  keys: { name: string; key: string }[]
}
type Mode = "export" | "import"

function download(backup: Envelope) {
  const blob = new Blob([JSON.stringify(backup)], { type: "application/json" })
  const url = URL.createObjectURL(blob)
  const link = document.createElement("a")
  link.href = url
  link.download = "push-config-" + new Date().toISOString().replace(/[:.]/g, "-") + ".json"
  link.click()
  window.setTimeout(() => URL.revokeObjectURL(url), 1000)
}

async function readBackup(file: File): Promise<Envelope> {
  if (file.size > 6 * 1024 * 1024) throw new Error("备份文件不能超过 6 MiB")
  try {
    const backup = JSON.parse(await file.text())
    if (backup?.header?.format !== "push-config" || typeof backup.ciphertext !== "string" ||
        Object.keys(backup).some((key) => !["header", "ciphertext"].includes(key))) throw new Error()
    return backup
  } catch {
    throw new Error("请选择 Push 导出的加密 JSON 备份")
  }
}

function Contents({ summary }: { summary: Summary }) {
  const kinds: [string, string[]][] = [
    ["通道", summary.channels],
    ["群组", summary.groups],
    ["Webhook", summary.webhooks],
    ["消息模板", summary.templates],
  ]
  return (
    <>
      {kinds.map(([label, list]) => (
        <details key={label} className="extra">
          <summary>{label} · {list.length}</summary>
          <p>{list.join("、") || "无"}</p>
        </details>
      ))}
      <p>本机默认通道仍为「{summary.default_channel}」。固定目标按备份中的关联恢复。</p>
      {summary.follows_default.length > 0 && (
        <p>以下接口会跟随本机默认通道，后续也会自动切换。{summary.follows_default.join("、")}</p>
      )}
      {summary.disabled_hooks.length > 0 && (
        <p>目标不可用的接口将以停用状态恢复，请检查后再手动启用。{summary.disabled_hooks.join("、")}</p>
      )}
      {summary.conflicts.length > 0 && (
        <Alert text={"以下名称与本机配置冲突，整包未导入。请处理重名后重新预览。\n" + summary.conflicts.join("、")} />
      )}
    </>
  )
}

export function Backup({ refresh }: { refresh: () => void }) {
  const [mode, display] = useState<Mode>()
  const [passphrase, password] = useState("")
  const [repeat, verify] = useState("")
  const [file, choose] = useState<File>()
  const [backup, store] = useState<Envelope>()
  const [review, show] = useState<Review>()
  const [busy, wait] = useState(false)
  const [problem, warn] = useState("")
  const [notice, notify] = useState("")
  const exporting = mode === "export"
  const showingKeys = !!review?.imported && review.keys.length > 0
  function forget() {
    password("")
    verify("")
    choose(undefined)
    store(undefined)
  }
  function reset(next?: Mode) {
    forget()
    display(next)
    show(undefined)
    warn("")
    if (next) notify("")
  }
  async function prepare() {
    if (busy || review) return
    warn("")
    wait(true)
    try {
      if (exporting) {
        if (passphrase !== repeat) throw new Error("两次输入的口令不一致")
        download(await api<Envelope>("backup/export", "POST", { passphrase }))
        reset()
        notify("已生成加密备份，请确认文件已下载并妥善保管口令。")
      } else {
        if (!file) throw new Error("请选择备份文件")
        const envelope = await readBackup(file)
        const result = await api<Review>("backup/preview", "POST", { passphrase, backup: envelope })
        if (result.confirmation) store(envelope)
        else forget()
        show(result)
      }
    } catch (e) {
      warn(reason(e))
    } finally {
      wait(false)
    }
  }
  async function restore() {
    if (!review?.confirmation || !backup || busy) return
    warn("")
    wait(true)
    try {
      const result = await api<Review>("backup/import", "POST", {
        passphrase,
        backup,
        confirm: review.confirmation,
      })
      show(result)
      forget()
      notify("已完成配置导入。原有通道和默认设置保持不变。")
      refresh()
    } catch (e) {
      warn(reason(e))
    } finally {
      wait(false)
    }
  }

  return (
    <LayerCard className="guide-panel">
      <h2>配置备份与恢复</h2>
      <p className="muted">
        加密备份包含通道凭据、群组成员、Webhook 规则和消息模板。登录信息、推送令牌、原接口密钥和消息记录不随配置迁移。
      </p>
      <div className="inline-item wrap-items">
        <Button icon={DownloadSimple} onClick={() => reset("export")}>导出备份</Button>
        <Button icon={UploadSimple} onClick={() => reset("import")}>导入备份</Button>
      </div>
      {notice && <p role="status">{notice}</p>}
      <Dialog.Root
        open={!!mode}
        onOpenChange={(open) => !open && reset()}
        dismissDisabled={busy || showingKeys}
      >
        <Dialog.Content closeLabel="关闭">
          <Dialog.Title>
            {exporting ? "导出加密备份" : review?.imported ? "导入完成" : review ? "导入预览" : "导入配置备份"}
          </Dialog.Title>
          <Dialog.Body>
            {review ? (
              <div className="fields">
                {review.imported ? (
                  <>
                    <p role="status">{notice}</p>
                    {showingKeys && (
                      <p>请先保存以下新地址。密钥只显示一次，请同步更新外部系统中的调用地址。</p>
                    )}
                    {review.keys.map((entry) => (
                      <CopyValue key={entry.name} label={entry.name} value={location.origin + "/webhook/" + entry.key} />
                    ))}
                  </>
                ) : (
                  <>
                    <p>预览不会写入配置。确认后将整包新增到本机，导入的 Webhook 会生成新密钥。</p>
                    <Contents summary={review.summary} />
                    <div>
                      <Button type="button" variant="ghost" disabled={busy} onClick={() => reset("import")}>
                        重新选择文件
                      </Button>
                    </div>
                  </>
                )}
                <Alert text={problem} />
              </div>
            ) : (
              <form
                className="fields"
                id="backup"
                onSubmit={(e) => {
                  e.preventDefault()
                  void prepare()
                }}
              >
                {exporting ? (
                  <p>请设置独立的备份口令。丢失口令后无法解密，请将口令与备份文件分开保存。</p>
                ) : (
                  <Input
                    type="file"
                    label="加密 JSON 备份"
                    accept="application/json,.json"
                    required
                    disabled={busy}
                    onChange={(e) => choose(e.target.files?.[0])}
                  />
                )}
                <Input
                  type="password"
                  label="备份口令"
                  autoComplete={exporting ? "new-password" : "off"}
                  required
                  disabled={busy}
                  minLength={12}
                  value={passphrase}
                  onChange={(e) => password(e.target.value)}
                  description={exporting ? "至少 12 个字符，最多 1024 字节。" : "使用导出时设置的口令。"}
                />
                {exporting && (
                  <Input
                    type="password"
                    label="再次输入口令"
                    autoComplete="new-password"
                    required
                    disabled={busy}
                    value={repeat}
                    onChange={(e) => verify(e.target.value)}
                  />
                )}
                <Alert text={problem} />
              </form>
            )}
          </Dialog.Body>
          {review?.imported ? (
            <Dialog.Actions>
              <Dialog.Action onClick={() => reset()}>{showingKeys ? "已保存新地址" : "完成"}</Dialog.Action>
            </Dialog.Actions>
          ) : (
            <Dialog.Actions dismissLabel="取消">
              {review ? (
                <Dialog.Action disabled={!review.confirmation} loading={busy} onClick={() => void restore()}>
                  确认导入
                </Dialog.Action>
              ) : (
                <Dialog.Action form="backup" type="submit" loading={busy}>
                  {exporting ? "下载加密备份" : "预览备份"}
                </Dialog.Action>
              )}
            </Dialog.Actions>
          )}
        </Dialog.Content>
      </Dialog.Root>
    </LayerCard>
  )
}
