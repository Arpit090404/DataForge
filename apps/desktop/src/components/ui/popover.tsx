import { Popover as PopoverPrimitive } from '@base-ui/react/popover';
import { cn } from 'cn';
import type { ComponentProps, ReactNode } from 'react';

export const Popover = PopoverPrimitive.Root;
export const PopoverTrigger = PopoverPrimitive.Trigger;
export const PopoverTitle = PopoverPrimitive.Title;

export function PopoverContent({ children, className, align = 'end', side = 'bottom', anchor }: {
  children: ReactNode; className?: string; align?: 'start' | 'center' | 'end'; side?: 'top' | 'bottom';
  anchor?: ComponentProps<typeof PopoverPrimitive.Positioner>['anchor'];
}) {
  return <PopoverPrimitive.Portal>
    <PopoverPrimitive.Positioner anchor={anchor} side={side} align={align} sideOffset={4} positionMethod="fixed" className="z-50">
      <PopoverPrimitive.Popup className={cn('ui-popover-popup', className)} onKeyDown={event => event.stopPropagation()}>{children}</PopoverPrimitive.Popup>
    </PopoverPrimitive.Positioner>
  </PopoverPrimitive.Portal>;
}
