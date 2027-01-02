import { createContext, useContext, useEffect, useState, type ReactNode } from "react"
import { SkeletonLine, Tooltip } from "@cloudflare/kumo"
import { useRemote, type SiteInfo } from "../api"

export const defaultSite = { name: "Gateway", logo: "" }
export const defaultLogo = "/gateway.svg"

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
    // The public page owns its title and icon, even if site loads later.
    if (!site || /^\/status(?:\/|$)/.test(location.pathname)) return
    const icon = document.querySelector<HTMLLinkElement>('link[rel="icon"]')
    if (icon) icon.href = site.logo || defaultLogo
  }, [site])

  return <SiteContext.Provider value={{ site, error, saved }}>{children}</SiteContext.Provider>
}

export function useSiteTitle(page?: string) {
  const { site = defaultSite } = useContext(SiteContext)
  useEffect(() => {
    document.title = page ? page + " · " + site.name : site.name + " · 控制台"
  }, [site.name, page])
}

export function Brand({ preview }: { preview?: SiteInfo }) {
  const { site } = useContext(SiteContext)
  const info = preview ?? site
  if (!info) return (
    <div className="brand" aria-hidden>
      <SkeletonLine className="h-7 w-7 shrink-0 rounded-md" />
      <SkeletonLine className="w-20 rounded-full" />
    </div>
  )
  return (
    <div className="brand">
      <img src={info.logo || defaultLogo} width={29} height={29} alt="" />
      <Tooltip content={info.name} render={<span className="truncate-text" />}>{info.name}</Tooltip>
    </div>
  )
}
