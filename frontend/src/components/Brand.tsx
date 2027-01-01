import { createContext, useContext, useEffect, useState, type ReactNode } from "react"
import { SkeletonLine, Tooltip } from "@cloudflare/kumo"
import { useRemote, type SiteInfo } from "../api"

export const defaultSite = { name: "Push", logo: "" }
const defaultLogo = "/push.svg"

interface SiteState {
  site?: SiteInfo
  error: string
  saved: (site: SiteInfo) => void
}

export const SiteContext = createContext<SiteState>({ error: "", saved: () => {} })

export function SiteProvider({ children }: { children: ReactNode }) {
  const { data, error } = useRemote<SiteInfo>("site", 0)
  const [updated, saved] = useState<SiteInfo>()
  const site = updated ?? data ?? (error ? defaultSite : undefined)

  useEffect(() => {
    if (!site) return
    document.title = site.name + " · 消息推送"
    const icon = document.querySelector<HTMLLinkElement>('link[rel="icon"]')
    if (icon) icon.href = site.logo || defaultLogo
  }, [site])

  return <SiteContext.Provider value={{ site, error, saved }}>{children}</SiteContext.Provider>
}

export function Brand({ preview }: { preview?: SiteInfo }) {
  const { site } = useContext(SiteContext)
  const info = preview ?? site
  if (!info) return <SkeletonLine minWidth={80} maxWidth={100} blockHeight={29} />
  return (
    <div className="brand">
      <img src={info.logo || defaultLogo} width={29} height={29} alt="" />
      <Tooltip content={info.name} render={<span className="truncate-text" />}>{info.name}</Tooltip>
    </div>
  )
}
