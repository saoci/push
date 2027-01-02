import { act } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, expect, test, vi } from "vitest"

Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })
const listeners = new Set<() => void>()
let dark = false
const media = {
  get matches() { return dark },
  addEventListener(_type: string, fn: () => void) { listeners.add(fn) },
  removeEventListener(_type: string, fn: () => void) { listeners.delete(fn) },
}
Object.defineProperty(window, "matchMedia", { configurable: true, value: () => media })
const animations = Object.getOwnPropertyDescriptor(Element.prototype, "getAnimations")
let root: Root
let container: HTMLElement
const theme = () => import("../src/theme")

afterEach(async () => {
  if (root) await act(() => root.unmount())
  container?.remove()
  if (localStorage.getItem("gateway.theme")) (await theme()).setTheme("system")
  dark = false
  document.documentElement.removeAttribute("data-mode")
  localStorage.clear()
  vi.restoreAllMocks()
  if (!animations) Reflect.deleteProperty(Element.prototype, "getAnimations")
})

test("外观菜单提供三种选择并持久化，跟随系统时响应系统切换", async () => {
  const { ThemePicker } = await import("../src/components/ThemePicker")
  const { getThemePreference, resolvedTheme, useTheme } = await theme()
  function ThemeProbe() {
    return <output>{useTheme().theme}</output>
  }
  if (!animations) Object.defineProperty(Element.prototype, "getAnimations", { configurable: true, value: () => [] })
  container = document.createElement("div")
  document.body.append(container)
  root = createRoot(container)
  await act(() => root.render(<><ThemePicker /><ThemeProbe /></>))
  const output = container.querySelector("output")!
  expect(getThemePreference()).toBe("system")
  expect(resolvedTheme()).toBe("light")
  expect(document.documentElement.dataset.mode).toBe("light")
  const trigger = container.querySelector<HTMLButtonElement>('button[aria-label^="外观"]')!
  async function choose(label: string) {
    const options = () => [...document.querySelectorAll<HTMLElement>('[role="menuitemradio"]')]
    if (!options().length) await act(async () => trigger.click())
    const option = options().find((item) => item.textContent?.includes(label))!
    expect(option).toBeTruthy()
    await act(async () => option.click())
  }
  await choose("深色")
  expect(getThemePreference()).toBe("dark")
  expect(document.documentElement.dataset.mode).toBe("dark")
  expect(localStorage.getItem("gateway.theme")).toBe("dark")
  expect(container.querySelector('button[aria-label^="外观"]')?.getAttribute("aria-label")).toBe("外观：深色")
  await choose("浅色")
  expect(resolvedTheme()).toBe("light")
  expect(localStorage.getItem("gateway.theme")).toBe("light")
  await choose("跟随系统")
  expect(getThemePreference()).toBe("system")
  expect(localStorage.getItem("gateway.theme")).toBe("system")
  dark = true
  await act(() => listeners.forEach((listener) => listener()))
  expect(document.documentElement.dataset.mode).toBe("dark")
  expect(output.textContent).toBe("dark")
  dark = false
  await act(() => listeners.forEach((listener) => listener()))
  expect(output.textContent).toBe("light")
  await choose("浅色")
  dark = true
  await act(() => listeners.forEach((listener) => listener()))
  expect(output.textContent).toBe("light")
  expect(document.documentElement.dataset.mode).toBe("light")
})
