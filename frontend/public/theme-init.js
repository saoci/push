(() => {
  let selected = "system"
  try {
    selected = localStorage.getItem("gateway.theme") || "system"
  } catch {
    // Fall back to the system preference.
  }
  const dark = selected === "dark" ||
    (selected !== "light" && window.matchMedia?.("(prefers-color-scheme: dark)").matches)
  document.documentElement.dataset.mode = dark ? "dark" : "light"
})()
