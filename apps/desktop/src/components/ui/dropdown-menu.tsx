import { Menu } from '@base-ui/react/menu';
import { cn } from 'cn';
import type { ComponentProps, ReactNode } from 'react';

export const DropdownMenu = Menu.Root;
export const DropdownMenuTrigger = Menu.Trigger;
export const menuPopupClass = 'min-w-[135px] rounded-[var(--radius-default)] border border-[var(--color-border)] bg-[var(--color-surface-elevated)] p-[var(--space-1)] text-[length:var(--font-size-body)] text-[var(--color-text)] shadow-[0_6px_18px_var(--color-shadow)] outline-none';
export const menuItemClass = 'flex min-h-[var(--control-height-small)] cursor-pointer items-center gap-[var(--space-2)] rounded-[var(--radius-small)] px-[var(--space-2)] text-[var(--color-text-muted)] outline-none data-[highlighted]:bg-[var(--color-selected)] data-[highlighted]:text-[var(--color-text)] focus-visible:outline-2 focus-visible:outline-offset-[-2px] focus-visible:outline-[var(--color-focus-ring)] data-[disabled]:cursor-not-allowed data-[disabled]:opacity-50 [&_svg]:size-[var(--icon-size-default)] [&_svg]:shrink-0';

export function DropdownMenuContent({ children, className, align = 'end' }: { children: ReactNode; className?: string; align?: 'start' | 'center' | 'end' }) {
  return <Menu.Portal>
    <Menu.Positioner align={align} sideOffset={4} positionMethod="fixed" className="z-50">
      <Menu.Popup data-slot="menu-content" onClick={event => event.stopPropagation()} onKeyDown={event => event.stopPropagation()} className={cn(menuPopupClass, className)}>
        <Menu.Group>{children}</Menu.Group>
      </Menu.Popup>
    </Menu.Positioner>
  </Menu.Portal>;
}

export function DropdownMenuItem({ className, destructive, ...props }: ComponentProps<typeof Menu.Item> & { destructive?: boolean }) {
  return <Menu.Item data-slot="menu-item" className={cn(menuItemClass, destructive && 'text-[var(--color-destructive)] data-[highlighted]:text-[var(--color-error)]', className)} {...props} />;
}

export function DropdownMenuSeparator() {
  return <Menu.Separator className="my-[var(--space-1)] h-px bg-[var(--color-border)]" />;
}
