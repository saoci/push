import { useContext, useRef, useState } from "react"
import { Button, Input } from "@cloudflare/kumo"
import { UploadSimple } from "@phosphor-icons/react"
import { api, reason, type SiteInfo } from "../api"
import { formats, readLogo } from "../logo"
import { Brand, defaultSite, SiteContext } from "./Brand"
import { Alert, notify } from "./Common"
import { SectionPanel } from "./ListControls"
import { siteLogoHint, siteNameHint } from "./PageControls"
import { SiteLoading } from "./PageLoading"

export function SiteSettings() {
  const { site, error, saved } = useContext(SiteContext)
  const [draft, edit] = useState<SiteInfo>()
  const [problem, warn] = useState("")
  const [busy, setBusy] = useState<"reading" | "saving">()
  const picker = useRef<HTMLInputElement>(null)
  if (error) return <Alert text={"无法加载网站设置。" + error} />
  if (!site) return <SiteLoading />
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
    <SectionPanel title="网站设置">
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
        <p className="muted">{siteLogoHint}</p>
        <Input
          label="网站名称"
          value={current.name}
          required
          maxLength={32}
          disabled={!!busy}
          onChange={(event) => update({ ...current, name: event.target.value })}
          description={siteNameHint}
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
    </SectionPanel>
  )
}
