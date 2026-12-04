import { Combobox as Primitive } from '@base-ui/react/combobox';
import { Check } from 'lucide-react';
import { cn } from 'cn';
import type { ComponentProps, ReactNode } from 'react';
import { menuItemClass, menuPopupClass } from './dropdown-menu';
import { fieldStyles } from './field-styles';

export const Combobox = Primitive.Root;
export const ComboboxTrigger = Primitive.Trigger;
export const ComboboxList = Primitive.List;
export const ComboboxEmpty = Primitive.Empty;

export function ComboboxContent({ children, className }: { children: ReactNode; className?: string }) {
  return <Primitive.Portal>
    <Primitive.Positioner align="end" sideOffset={4} positionMethod="fixed" className="z-50">
      <Primitive.Popup className={cn(menuPopupClass, className)}>
        {children}
      </Primitive.Popup>
    </Primitive.Positioner>
  </Primitive.Portal>;
}

export function ComboboxInput({ className, ...props }: ComponentProps<typeof Primitive.Input>) {
  return <Primitive.Input {...props} className={cn(fieldStyles, 'h-[var(--control-height-small)] px-[var(--space-2)]', className)}/>;
}

export function ComboboxItem({ children, className, ...props }: ComponentProps<typeof Primitive.Item>) {
  return <Primitive.Item {...props} className={cn(menuItemClass, className)}>
    {children}<Primitive.ItemIndicator className="base-choice-indicator"><Check aria-hidden="true"/></Primitive.ItemIndicator>
  </Primitive.Item>;
}
