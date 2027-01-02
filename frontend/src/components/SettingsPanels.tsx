import type { ReactNode } from "react"
import { Button, ButtonGroup, Input, Switch } from "@cloudflare/kumo"
import { DownloadSimple, GithubLogo, UploadSimple } from "@phosphor-icons/react"
import type { Settings } from "../api"
import { SectionPanel } from "./ListControls"
import { FieldLoading, Line } from "./Loading"

export function BackupPanel({ open, children }: {
  open?: (mode: "export" | "import") => void
  children?: ReactNode
}) {
  return (
    <SectionPanel title="配置备份与恢复">
      <p className="muted">
        加密备份包含通道凭据、群组成员、Webhook 规则和消息模板。登录信息、推送令牌、原接口密钥、消息记录、监控和 DNS 数据不随配置迁移。
      </p>
      <ButtonGroup aria-label="配置备份操作">
        <Button icon={DownloadSimple} disabled={!open} onClick={() => open?.("export")}>导出备份</Button>
        <Button icon={UploadSimple} disabled={!open} onClick={() => open?.("import")}>导入备份</Button>
      </ButtonGroup>
      {children}
    </SectionPanel>
  )
}

export function GithubPanel({ loading, children }: { loading: boolean; children?: ReactNode }) {
  return (
    <SectionPanel title={<><GithubLogo weight="fill" size={20} aria-hidden />GitHub 登录</>}>
      {loading && (
        <div className="fields settings" role="status" aria-label="正在加载登录设置" aria-busy="true">
          <Line width="70%" />
          <div className="form-pair"><FieldLoading label="Client ID" /><FieldLoading label="Client Secret" /></div>
        </div>
      )}
      {children}
    </SectionPanel>
  )
}

export const shareNotice = "开启后，新消息会生成持有链接即可访问的详情页。关闭或更改服务地址将撤销此前的全部链接。"

function LimitField({ label, description, ...input }: {
  label: string
  description: string
  name: string
  min: number
  max: number
  defaultValue?: number
}) {
  if (input.defaultValue === undefined) return <FieldLoading label={label} description={description} />
  return <Input type="number" required label={label} description={description} {...input} />
}

export function StorageLimits({ data }: { data?: Settings }) {
  return (
    <>
      <div className="form-pair">
        <LimitField
          name="days" label="记录保留天数" min={0} max={3650} defaultValue={data?.retention_days}
          description="0 为永久保留。按整天清理已完成的消息，不影响排队和投递中的任务。"
        />
        <LimitField
          name="rpm" label="每分钟推送请求上限" min={1} max={60000} defaultValue={data?.rpm}
          description="按来源 IP 和凭证分别限流。使用反向代理时请配置 TRUSTED_PROXIES。"
        />
      </div>
      <LimitField
        name="idempotency_hours" label="幂等键有效期（小时）" min={1} max={168} defaultValue={data?.idempotency_hours}
        description="可设 1 至 168 小时。开启记录后，同一凭证可使用 Idempotency-Key 防止重复投递。修改仅影响新键。"
      />
    </>
  )
}

export function StorageLoading() {
  return (
    <SectionPanel title="消息与存储">
      <div className="fields settings">
        <Switch label="保存消息记录" disabled />
        <Line width="75%" />
        <Switch label="允许通过分享链接查看消息" disabled />
        <p className="muted">{shareNotice}</p>
        <StorageLimits />
        <div className="inline-item"><Button variant="primary" disabled>保存设置</Button></div>
      </div>
    </SectionPanel>
  )
}
