import { ContextMenu as Primitive } from '@base-ui/react/context-menu';
import { cn } from 'cn';
import type { ComponentProps, ReactNode } from 'react';
import { menuItemClass, menuPopupClass } from './dropdown-menu';

export const ContextMenu = Primitive.Root;
export function ContextMenuTrigger(props: ComponentProps<typeof Primitive.Trigger>) {
  return <Primitive.Trigger data-slot="context-menu-trigger" {...props}/>;
}

export function ContextMenuContent({ children }: { children: ReactNode }) {
  return <Primitive.Portal>
    <Primitive.Positioner className="z-50">
      <Primitive.Popup data-slot="context-menu-content" className={menuPopupClass} onClick={event => event.stopPropagation()} onKeyDown={event => event.stopPropagation()}>{children}</Primitive.Popup>
    </Primitive.Positioner>
  </Primitive.Portal>;
}

export function ContextMenuItem({ className, destructive, ...props }: ComponentProps<typeof Primitive.Item> & { destructive?: boolean }) {
  return <Primitive.Item data-slot="context-menu-item" className={cn(menuItemClass, destructive && 'text-[var(--color-destructive)] data-[highlighted]:text-[var(--color-error)]', className)} {...props} />;
}
