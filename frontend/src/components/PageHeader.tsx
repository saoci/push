import { createContext, useContext, useState, type ReactNode } from "react"
import { createPortal } from "react-dom"
import { Breadcrumbs } from "@cloudflare/kumo"
import { House } from "@phosphor-icons/react"

const ActionSlot = createContext<HTMLDivElement | null>(null)

// Keep actions owned by the current page while the breadcrumb stays mounted.
export function PageActions({ children }: { children: ReactNode }) {
  const slot = useContext(ActionSlot)
  return slot && createPortal(children, slot)
}

// Adapted from Cloudflare Kumo's Page Header block (MIT, see docs/third-party.md).
export function PageLayout({ navigation, parent, label, children }: {
  navigation?: ReactNode
  parent?: { title: string; hash: string }
  label: string
  children: ReactNode
}) {
  const [slot, setSlot] = useState<HTMLDivElement | null>(null)
  return (
    <>
      <header className="page-header">
        <div className="page-breadcrumbs">
          {navigation}
          {label === "概览" ? <h1>{label}</h1> : (
            <Breadcrumbs aria-label="页面路径">
              <Breadcrumbs.Link href="#overview" icon={<House size={16} />}>概览</Breadcrumbs.Link>
              <Breadcrumbs.Separator />
              {parent && <Breadcrumbs.Link href={parent.hash}>{parent.title}</Breadcrumbs.Link>}
              {parent && <Breadcrumbs.Separator />}
              <Breadcrumbs.Current><span role="heading" aria-level={1}>{label}</span></Breadcrumbs.Current>
            </Breadcrumbs>
          )}
        </div>
        <div className="page-actions" ref={setSlot} />
      </header>
      <ActionSlot.Provider value={slot}>{children}</ActionSlot.Provider>
    </>
  )
}
