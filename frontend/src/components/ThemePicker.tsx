import { Button, DropdownMenu as Menu } from "@cloudflare/kumo"
import { Desktop, Moon, Sun } from "@phosphor-icons/react"
import { useTheme, type ThemePreference } from "../theme"

const choices: { value: ThemePreference; label: string }[] = [
  { value: "system", label: "跟随系统" },
  { value: "light", label: "浅色" },
  { value: "dark", label: "深色" },
]

export function ThemePicker({ disabled = false }: { disabled?: boolean }) {
  const { preference, theme, setTheme } = useTheme()
  const Icon = preference === "system" ? Desktop : theme === "dark" ? Moon : Sun
  const label = choices.find((choice) => choice.value === preference)?.label ?? "跟随系统"
  return (
    <div className="theme-picker">
      <Menu>
        <Menu.Trigger disabled={disabled} render={<Button variant="ghost" shape="square" aria-label={"外观：" + label} />}>
          <Icon size={18} aria-hidden />
        </Menu.Trigger>
        <Menu.Content align="end">
          <Menu.RadioGroup value={preference} onValueChange={(value) => setTheme(value as ThemePreference)}>
            <Menu.Label>外观</Menu.Label>
            {choices.map((choice) => (
              <Menu.RadioItem key={choice.value} value={choice.value}>
                {choice.label}
                <Menu.RadioItemIndicator />
              </Menu.RadioItem>
            ))}
          </Menu.RadioGroup>
        </Menu.Content>
      </Menu>
    </div>
  )
}
