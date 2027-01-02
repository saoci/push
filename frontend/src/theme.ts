import { useSyncExternalStore } from "react"

export type ThemePreference = "system" | "light" | "dark"
export type ResolvedTheme = "light" | "dark"

const storageKey = "gateway.theme"
const media = typeof window !== "undefined" ? window.matchMedia?.("(prefers-color-scheme: dark)") : undefined
const listeners = new Set<() => void>()

function stored(): ThemePreference {
  try {
    const value = localStorage.getItem(storageKey)
    return value === "light" || value === "dark" ? value : "system"
  } catch {
    return "system"
  }
}

let preference = stored()

export function resolvedTheme(value = preference): ResolvedTheme {
  return value === "system" ? (media?.matches ? "dark" : "light") : value
}

function apply() {
  if (typeof document !== "undefined") document.documentElement.dataset.mode = resolvedTheme()
}

function notify() {
  apply()
  listeners.forEach((listener) => listener())
}

export function setTheme(value: ThemePreference) {
  preference = value
  try { localStorage.setItem(storageKey, value) } catch { /* The current render still follows the selected appearance. */ }
  notify()
}

export function subscribeTheme(listener: () => void) {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

export function getThemePreference() {
  return preference
}

media?.addEventListener?.("change", () => { if (preference === "system") notify() })
if (typeof window !== "undefined") {
  window.addEventListener("storage", (event) => {
    if (event.key !== storageKey && event.key !== null) return
    preference = stored()
    notify()
  })
}
apply()

export function useTheme() {
  const value = useSyncExternalStore(subscribeTheme, getThemePreference, getThemePreference)
  return { preference: value, theme: resolvedTheme(value), setTheme }
}
