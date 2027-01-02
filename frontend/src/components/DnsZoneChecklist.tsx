import { useMemo, useState } from "react"
import { Button, Checkbox } from "@cloudflare/kumo"
import { matches } from "../dns"
import { Search } from "./DnsControls"

export interface ZoneChoice {
  key: string
  name: string
  count?: number | null
  status?: string
}

interface Props {
  searchLabel: string
  choices: ZoneChoice[]
  selected: Set<string>
  change: (keys: Set<string>) => void
  disabled: boolean
}

export function DnsZoneChecklist({ searchLabel, choices, selected, change, disabled }: Props) {
  const [query, search] = useState("")
  const [limit, show] = useState(50)
  const filtered = useMemo(() => choices.filter((z) => matches(query, z.name)), [choices, query])
  const checkedResults = filtered.filter((z) => selected.has(z.key))
  const total = checkedResults.length
  const hidden = selected.size - total
  const repeated = useMemo(() => {
    const seen = new Set<string>()
    const duplicates = new Set<string>()
    for (const z of choices) {
      if (seen.has(z.name)) duplicates.add(z.name)
      seen.add(z.name)
    }
    return duplicates
  }, [choices])

  function check(items: ZoneChoice[], checked: boolean) {
    const keys = new Set(selected)
    for (const z of items) {
      if (checked) keys.add(z.key)
      else keys.delete(z.key)
    }
    change(keys)
  }

  return (
    <div className="dns-import" onKeyDown={(e) => {
      if (e.key === "Enter" && e.target instanceof HTMLInputElement && e.target.type === "search") e.preventDefault()
    }}>
      <Search label={searchLabel} value={query} change={(s) => { search(s); show(50) }} />
      <div className="dns-import-head">
        <Checkbox
          label={query ? "全选搜索结果" : "全选"} checked={!!total && total === filtered.length}
          indeterminate={!!total && total < filtered.length} disabled={!filtered.length || disabled}
          onCheckedChange={(v) => check(filtered, v)}
        />
        <span className="muted" role="status">已选 {selected.size} / {choices.length}</span>
      </div>
      {hidden > 0 && (
        <div className="dns-import-head">
          <span className="muted">搜索结果外已选 {hidden} 个</span>
          <Button variant="ghost" size="sm"
            type="button" className="text-action" disabled={disabled}
            onClick={() => change(new Set(checkedResults.map((z) => z.key)))}
          >
            取消勾选这 {hidden} 个
          </Button>
        </div>
      )}
      <div className="dns-import-list">
        {!filtered.length && <p className="muted">没有匹配的域名</p>}
        {filtered.slice(0, limit).map((z) => (
          <div key={z.key}>
            <Checkbox
              label={z.name + (repeated.has(z.name) ? " #" + z.key.slice(0, 8) : "")}
              checked={selected.has(z.key)} disabled={disabled} onCheckedChange={(v) => check([z], v)}
            />
            {z.status && <span className="muted">{z.status}</span>}
            {z.count != null && <span className="muted">{z.count} 条</span>}
          </div>
        ))}
        {filtered.length > limit && (
          <Button variant="ghost" size="sm" type="button" className="text-action" onClick={() => show(limit + 50)}>显示更多</Button>
        )}
      </div>
    </div>
  )
}
