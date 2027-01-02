import { useCallback, useState } from "react"

export interface DialogVisibility {
  open: boolean
  onOpenChangeComplete: (open: boolean) => void
}

// Preserve the form and its original data through Kumo's exit transition.
export function useDialogState<T>() {
  const [value, setValue] = useState<T>()
  const [open, setOpen] = useState(false)
  const show = useCallback((next: T | undefined) => {
    if (next !== undefined) setValue(next)
    setOpen(next !== undefined)
  }, [])
  const visibility: DialogVisibility = {
    open,
    onOpenChangeComplete(visible) {
      if (!visible && !open) setValue(undefined)
    },
  }
  return [value, show, visibility] as const
}
