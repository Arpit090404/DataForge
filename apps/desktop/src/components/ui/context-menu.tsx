import { ContextMenu as Primitive } from '@base-ui/react/context-menu';
import { cn } from 'cn';
import type { ComponentProps, ComponentPropsWithRef, ReactNode } from 'react';
import { menuItemClass, menuPopupClass } from './dropdown-menu';

export const ContextMenu = Primitive.Root;
export function ContextMenuTrigger({ onContextMenu, ...props }: ComponentPropsWithRef<typeof Primitive.Trigger>) {
  return <Primitive.Trigger data-slot="context-menu-trigger" {...props} onContextMenu={event => {
    if (event.target instanceof Element && event.target.closest('input, textarea, select, [data-slot="select-trigger"], [contenteditable="true"]')) {
      event.preventBaseUIHandler();
      event.stopPropagation();
      return;
    }
    onContextMenu?.(event);
  }}/>;
}

export function ContextMenuContent({ children }: { children: ReactNode }) {
  return <Primitive.Portal>
    <Primitive.Positioner className="z-50">
      <Primitive.Popup data-slot="context-menu-content" className={menuPopupClass} onClick={event => event.stopPropagation()} onKeyDown={event => event.stopPropagation()}><Primitive.Group>{children}</Primitive.Group></Primitive.Popup>
    </Primitive.Positioner>
  </Primitive.Portal>;
}

export function ContextMenuItem({ className, destructive, ...props }: ComponentProps<typeof Primitive.Item> & { destructive?: boolean }) {
  return <Primitive.Item data-slot="context-menu-item" className={cn(menuItemClass, destructive && 'text-[var(--color-destructive)] data-[highlighted]:text-[var(--color-error)]', className)} {...props} />;
}

export function ContextMenuSeparator() {
  return <Primitive.Separator className="my-[var(--space-1)] h-px bg-[var(--color-border)]"/>;
}
