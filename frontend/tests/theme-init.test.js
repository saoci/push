import { afterEach, expect, test, vi } from "vitest"

afterEach(() => {
  localStorage.clear()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
  vi.resetModules()
  delete document.documentElement.dataset.mode
})

test.each([
  ["light", true, "light"],
  ["dark", false, "dark"],
  ["system", true, "dark"],
  ["invalid", true, "dark"],
  [null, false, "light"],
  [null, true, "dark"],
])("启动脚本与应用一致：偏好 %s，系统深色 %s", async (value, matches, expected) => {
  vi.stubGlobal("matchMedia", () => ({ matches }))
  if (value) localStorage.setItem("gateway.theme", value)
  await import("../public/theme-init.js")
  expect(document.documentElement.dataset.mode).toBe(expected)
  const { resolvedTheme } = await import("../src/theme")
  expect(resolvedTheme()).toBe(expected)
})
