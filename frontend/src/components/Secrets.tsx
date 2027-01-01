import { useState } from "react"
import { Button, Input, LayerDialog as Dialog } from "@cloudflare/kumo"
import { Copy, Check } from "@phosphor-icons/react"

export function CopyValue({ label, value }: { label: string; value: string }) {
  const [result, setResult] = useState("")
  async function copy() {
    try {
      await navigator.clipboard.writeText(value)
      setResult("已复制")
    } catch {
      setResult("请选中上方内容手动复制")
    }
  }
  return (
    <div className="copy-value">
      <Input label={label} readOnly value={value} onFocus={(e) => e.target.select()} />
      <Button type="button" icon={result === "已复制" ? Check : Copy} onClick={copy}>
        {result === "已复制" ? "已复制" : "复制"}
      </Button>
      {result && result !== "已复制" && <span className="muted">{result}</span>}
    </div>
  )
}

export function OneTimeKey({
  value,
  label,
  close,
}: {
  value: string
  label: string
  close: () => void
}) {
  return (
    <Dialog.Root open={!!value} onOpenChange={(v) => !v && close()}>
      <Dialog.Content closeLabel="关闭">
        <Dialog.Title>保存{label}</Dialog.Title>
        <Dialog.Body>
          <div className="fields">
            <p>仅显示一次。请保存到安全位置，切勿公开分享。</p>
            {label === "通道令牌" && (
              <p className="muted">仅能向当前通道或群组的预设接收人发送，调用时省略 channel 和 to。</p>
            )}
            <CopyValue key={value} label={label} value={value} />
          </div>
        </Dialog.Body>
        <Dialog.Actions>
          <Dialog.Action onClick={close}>已保存</Dialog.Action>
        </Dialog.Actions>
      </Dialog.Content>
    </Dialog.Root>
  )
}
