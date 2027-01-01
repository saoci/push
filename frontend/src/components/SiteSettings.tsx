import { useContext, useRef, useState } from "react"
import { Button, Input, LayerCard } from "@cloudflare/kumo"
import { UploadSimple } from "@phosphor-icons/react"
import { api, reason, type SiteInfo } from "../api"
import { Brand, defaultSite, SiteContext } from "./Brand"
import { Alert, notify } from "./Common"
import { RowLoading } from "./Loading"

const formats = ["image/png", "image/jpeg", "image/webp", "image/svg+xml"]

async function readLogo(file: File) {
  if (!formats.includes(file.type)) throw new Error("请选择 PNG、JPG、WebP 或 SVG 图片")
  if (file.size > 5 * 1024 * 1024) throw new Error("Logo 文件不能超过 5 MiB")
  const image = new Image()
  image.src = await new Promise<string>((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => resolve(String(reader.result))
    reader.onerror = () => reject(new Error("无法读取图片，请重新选择"))
    reader.readAsDataURL(file)
  })
  try {
    await image.decode()
  } catch {
    throw new Error("无法识别图片，请重新选择")
  }
  // Fit the entire image into the square used for the sidebar and favicon.
  const canvas = document.createElement("canvas")
  const side = 96
  canvas.width = canvas.height = side
  const ctx = canvas.getContext("2d")
  if (!ctx || !image.naturalWidth || !image.naturalHeight) throw new Error("无法处理这张图片")
  const scale = side / Math.max(image.naturalWidth, image.naturalHeight)
  const width = image.naturalWidth * scale
  const height = image.naturalHeight * scale
  ctx.imageSmoothingQuality = "high"
  ctx.drawImage(image, (side - width) / 2, (side - height) / 2, width, height)
  return canvas.toDataURL("image/png")
}

export function SiteSettings() {
  const { site, error, saved } = useContext(SiteContext)
  const [draft, edit] = useState<SiteInfo>()
  const [problem, warn] = useState("")
  const [busy, setBusy] = useState<"reading" | "saving">()
  const picker = useRef<HTMLInputElement>(null)
  if (error) return <Alert text={"无法加载网站设置。" + error} />
  if (!site) return <RowLoading label="正在加载网站设置" />
  const current = draft ?? site
  const name = current.name.trim()
  const dirty = name !== site.name || current.logo !== site.logo

  function update(next: SiteInfo) {
    edit(next)
    warn("")
  }

  async function choose(file: File) {
    warn("")
    setBusy("reading")
    try {
      edit({ ...current, logo: await readLogo(file) })
    } catch (e) {
      warn(reason(e))
    } finally {
      setBusy(undefined)
    }
  }

  async function save() {
    if (!dirty || busy) return
    if (!name) return warn("请填写网站名称")
    setBusy("saving")
    warn("")
    try {
      saved(await api<SiteInfo>("site", "PUT", { name, logo: current.logo }))
      edit(undefined)
      notify("网站设置已保存")
    } catch (e) {
      warn(reason(e))
    } finally {
      setBusy(undefined)
    }
  }

  return (
    <LayerCard className="guide-panel">
      <h2>网站设置</h2>
      <form
        className="fields settings"
        onSubmit={(event) => {
          event.preventDefault()
          void save()
        }}
      >
        <div className="site-preview" aria-label="网站标识预览" role="group">
          <Brand preview={{ name: name || "网站名称", logo: current.logo }} />
          <div className="inline-item wrap-items">
            <input
              ref={picker}
              type="file"
              hidden
              aria-label="网站 Logo"
              accept={formats.join(",")}
              onChange={(event) => {
                const file = event.target.files?.[0]
                event.target.value = ""
                if (file) void choose(file)
              }}
            />
            <Button
              type="button"
              icon={UploadSimple}
              disabled={!!busy}
              loading={busy === "reading"}
              onClick={() => picker.current?.click()}
            >
              更换 Logo
            </Button>
            {current.logo && (
              <Button type="button" variant="ghost" disabled={!!busy} onClick={() => update({ ...current, logo: "" })}>
                恢复默认 Logo
              </Button>
            )}
          </div>
        </div>
        <p className="muted">支持 PNG、JPG、WebP 和 SVG，最大 5 MiB。建议使用正方形图片。</p>
        <Input
          label="网站名称"
          value={current.name}
          required
          maxLength={32}
          disabled={!!busy}
          onChange={(event) => update({ ...current, name: event.target.value })}
          description="显示在登录页、侧栏、浏览器标签页和消息分享页。"
        />
        <Alert text={problem} />
        <div className="inline-item wrap-items">
          <Button type="submit" variant="primary" disabled={!!busy || !dirty} loading={busy === "saving"}>
            保存网站设置
          </Button>
          <Button type="button" variant="ghost" disabled={!!busy} onClick={() => update(defaultSite)}>
            恢复默认
          </Button>
        </div>
      </form>
    </LayerCard>
  )
}
