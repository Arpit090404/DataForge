import { Combobox as Primitive } from '@base-ui/react/combobox';
import { Check } from 'lucide-react';
import { cn } from 'cn';
import type { ComponentProps, ReactNode } from 'react';
import { menuItemClass, menuPopupClass } from './dropdown-menu';
import { InputGroupInput } from './input-group';

export const Combobox = Primitive.Root;
export const ComboboxTrigger = Primitive.Trigger;
export const ComboboxList = Primitive.List;
export const ComboboxEmpty = Primitive.Empty;
export const ComboboxGroup = Primitive.Group;
export const ComboboxGroupLabel = Primitive.GroupLabel;
export const ComboboxCollection = Primitive.Collection;

export function ComboboxContent({ children, className, align = 'end' }: { children: ReactNode; className?: string; align?: 'start' | 'center' | 'end' }) {
  return <Primitive.Portal>
    <Primitive.Positioner align={align} sideOffset={4} positionMethod="fixed" className="z-50">
      <Primitive.Popup className={cn(menuPopupClass, className)}>
        {children}
      </Primitive.Popup>
    </Primitive.Positioner>
  </Primitive.Portal>;
}

export function ComboboxInput(props: Omit<ComponentProps<typeof Primitive.Input>, 'render'>) {
  return <Primitive.Input {...props} render={<InputGroupInput/>}/>;
}

export function ComboboxItem({ children, className, ...props }: ComponentProps<typeof Primitive.Item>) {
  return <Primitive.Item {...props} className={cn(menuItemClass, className)}>
    {children}<Primitive.ItemIndicator className="base-choice-indicator"><Check aria-hidden="true"/></Primitive.ItemIndicator>
  </Primitive.Item>;
}
