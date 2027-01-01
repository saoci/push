import { useState, type ComponentProps } from "react"
import { ClipboardText, InputGroup, LayerDialog as Dialog, SensitiveInput } from "@cloudflare/kumo"
import { Eye, EyeSlash } from "@phosphor-icons/react"

type SecretProps = Omit<ComponentProps<typeof InputGroup.Input>, "type"> & {
  label: string
  description?: string
  disabled?: boolean
}

// SensitiveInput reveals new text as it is typed. Credentials stay masked until explicitly shown.
export function SecretField({ label, description, required, disabled, ...input }: SecretProps) {
  const [visible, reveal] = useState(false)
  const action = (visible ? "隐藏" : "显示") + label
  return (
    <InputGroup label={label} description={description} required={required} disabled={disabled}>
      <InputGroup.Input aria-label={label} {...input} required={required} type={visible ? "text" : "password"} />
      <InputGroup.Addon align="end">
        <InputGroup.Button
          icon={visible ? EyeSlash : Eye}
          shape="square"
          aria-label={action}
          tooltip={action}
          onClick={() => reveal(!visible)}
        />
      </InputGroup.Addon>
    </InputGroup>
  )
}

export function CopyValue({ label, value }: { label: string; value: string }) {
  return (
    <div className="copy-value" role="group" aria-label={label}>
      <span>{label}</span>
      <ClipboardText
        text={value}
        labels={{ copyAction: "复制" + label }}
        tooltip={{ text: "复制", copiedText: "已复制" }}
      />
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
            <SensitiveInput key={value} label={label} value={value} readOnly onFocus={(e) => e.target.select()} />
          </div>
        </Dialog.Body>
        <Dialog.Actions>
          <Dialog.Action onClick={close}>已保存</Dialog.Action>
        </Dialog.Actions>
      </Dialog.Content>
    </Dialog.Root>
  )
}
