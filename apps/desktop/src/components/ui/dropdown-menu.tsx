import { Menu } from '@base-ui/react/menu';
import { Check } from 'lucide-react';
import { cn } from 'cn';
import type { ComponentProps, ReactNode } from 'react';

export const DropdownMenu = Menu.Root;
export const DropdownMenuTrigger = Menu.Trigger;
export const DropdownMenuRadioGroup = Menu.RadioGroup;
export const menuPopupClass = 'min-w-[135px] rounded-[var(--radius-default)] border border-[var(--color-border)] bg-[var(--color-surface-elevated)] p-[var(--space-1)] text-[length:var(--font-size-body)] text-[var(--color-text)] shadow-[0_6px_18px_var(--color-shadow)] outline-none';
export const menuItemClass = 'flex min-h-[var(--control-height-small)] cursor-pointer items-center gap-[var(--space-2)] rounded-[var(--radius-small)] px-[var(--space-2)] font-[var(--font-weight-semibold)] text-[var(--color-text-secondary)] outline-none data-[highlighted]:text-[var(--color-text)] focus-visible:underline focus-visible:underline-offset-[3px] data-[disabled]:cursor-not-allowed data-[disabled]:text-[var(--color-text-muted)] [&_svg]:size-[var(--icon-size-default)] [&_svg]:shrink-0';

export function DropdownMenuContent({ children, className, align = 'end', side = 'bottom' }: {
  children: ReactNode; className?: string; align?: 'start' | 'center' | 'end'; side?: 'top' | 'bottom';
}) {
  return <Menu.Portal>
    <Menu.Positioner align={align} side={side} sideOffset={4} positionMethod="fixed" className="z-50">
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

export function DropdownMenuRadioItem({ children, className, ...props }: ComponentProps<typeof Menu.RadioItem>) {
  return <Menu.RadioItem data-slot="menu-item" className={cn(menuItemClass, className)} {...props}>
    <span className="inline-flex size-[var(--icon-size-default)] shrink-0" aria-hidden="true">
      <Menu.RadioItemIndicator><Check/></Menu.RadioItemIndicator>
    </span>
    {children}
  </Menu.RadioItem>;
}
