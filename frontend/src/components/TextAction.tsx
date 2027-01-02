import { Button, cn, type ButtonProps } from "@cloudflare/kumo"

export function TextAction({ className, ...props }: ButtonProps) {
  return <Button variant="ghost" size="sm" {...props} className={cn("text-action", className)} />
}
