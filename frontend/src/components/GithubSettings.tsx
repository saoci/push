import { useState } from "react"
import { Button, Checkbox, Input, LayerCard, LayerDialog as Dialog } from "@cloudflare/kumo"
import { ArrowSquareOut, GithubLogo } from "@phosphor-icons/react"
import { api, reason, startGithub, useRemote, type LoginMethods } from "../api"
import { Alert } from "./Common"
import { CopyValue } from "./Secrets"
import { PanelLoading } from "./Loading"

const callback = location.origin + "/api/auth/github/callback"
const secure =
  location.protocol === "https:" || ["localhost", "127.0.0.1", "[::1]"].includes(location.hostname)

export function GithubSettings({ revision, refresh }: { revision: number; refresh: () => void }) {
  const { data, error, loading } = useRemote<LoginMethods>("auth/github", revision)
  const [problem, report] = useState("")
  const [busy, working] = useState(false)
  const [confirm, ask] = useState<"解除绑定" | "关闭密码登录">()

  async function run(task: () => Promise<void>) {
    working(true)
    report("")
    try {
      await task()
      ask(undefined)
    } catch (e) {
      report(reason(e))
    } finally {
      working(false)
    }
  }

  function bind(form: HTMLFormElement) {
    const fields = new FormData(form)
    void run(async () => {
      await startGithub({
        client_id: String(fields.get("client_id")).trim(),
        client_secret: String(fields.get("client_secret")).trim(),
      })
      form.reset()
    })
  }

  function tokenLogin(enabled: boolean) {
    void run(async () => {
      await api("settings/github", "PUT", { token_login: enabled })
      refresh()
    })
  }

  function unbind() {
    void run(async () => {
      await api("settings/github", "DELETE")
      // Unlinking also ends the current session if it came from GitHub.
      location.reload()
    })
  }

  return (
    <LayerCard className="guide-panel">
      <h2 className="inline-item">
        <GithubLogo weight="fill" size={20} aria-hidden />
        GitHub 登录
      </h2>
      {!data && loading && <PanelLoading label="正在加载登录设置" />}
      {data?.github && (
        <>
          <p>
            已绑定 <strong>@{data.login}</strong>（ID {data.user_id}）
            {data.origin !== location.origin && (
              <span className="muted"> · 登录地址 {data.origin}</span>
            )}
          </p>
          <div className="fields settings">
            <Checkbox
              controlFirst
              label="允许密码登录（管理令牌）"
              checked={data.token_login}
              disabled={busy || loading}
              onCheckedChange={(v) => {
                report("")
                if (v) tokenLogin(true)
                else ask("关闭密码登录")
              }}
            />
            <p className="muted">
              {data.token_login
                ? "关闭后，新登录只能使用已绑定的 GitHub 账号。"
                : "目前只能通过 GitHub 登录。重新开启后，可使用原管理令牌登录。"}
            </p>
          </div>
          <div>
            <Button
              disabled={busy}
              onClick={() => {
                report("")
                ask("解除绑定")
              }}
            >
              解除绑定
            </Button>
          </div>
        </>
      )}
      {data &&
        !data.github &&
        (secure ? (
          <form
            className="fields settings"
            onSubmit={(e) => {
              e.preventDefault()
              bind(e.currentTarget)
            }}
          >
            <p>
              在 GitHub{" "}
              <a
                className="text-action"
                href="https://github.com/settings/applications/new"
                target="_blank"
                rel="noreferrer"
              >
                创建 OAuth App <ArrowSquareOut aria-hidden size={14} className="external-icon" />
              </a>
              ，Homepage URL 填写 <code>{location.origin}</code>，回调地址复制下方内容。
            </p>
            <CopyValue label="Authorization callback URL" value={callback} />
            <div className="form-pair">
              <Input
                name="client_id"
                label="Client ID"
                required
                maxLength={256}
                autoComplete="off"
              />
              <Input
                name="client_secret"
                label="Client Secret"
                type="password"
                required
                maxLength={256}
                autoComplete="new-password"
              />
            </div>
            <p className="muted">
              授权后，该 GitHub 账号将拥有控制台管理权限。请确认选中了自己的账号。
            </p>
            <div>
              <Button variant="primary" type="submit" loading={busy}>
                前往 GitHub 绑定
              </Button>
            </div>
          </form>
        ) : (
          <p className="muted">请使用 HTTPS 或本机回环地址打开控制台，再绑定 GitHub 账号。</p>
        ))}
      <Alert text={error || (!confirm ? problem : "")} />
      <Dialog.Alert
        open={!!confirm}
        onOpenChange={(open) => {
          if (!open) {
            ask(undefined)
            report("")
          }
        }}
        dismissDisabled={busy}
      >
        <Dialog.Content size="sm" closeLabel="关闭">
          <Dialog.Title>{confirm}</Dialog.Title>
          <Dialog.Body>
            <p>
              {confirm === "解除绑定"
                ? "将删除本地保存的 GitHub 应用凭据，结束所有 GitHub 登录会话，并恢复管理令牌登录。请确保你保留了 ADMIN_TOKEN。"
                : "已有会话继续有效。退出后只能使用 @" +
                  data?.login +
                  " 登录，请先确认你能访问该账号。"}
            </p>
            <Alert text={problem} />
          </Dialog.Body>
          <Dialog.Actions dismissLabel="取消">
            <Dialog.Action
              variant="destructive"
              loading={busy}
              onClick={() => (confirm === "解除绑定" ? unbind() : tokenLogin(false))}
            >
              确认{confirm}
            </Dialog.Action>
          </Dialog.Actions>
        </Dialog.Content>
      </Dialog.Alert>
    </LayerCard>
  )
}
