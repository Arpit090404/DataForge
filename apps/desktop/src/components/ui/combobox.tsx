import { Combobox as Primitive } from '@base-ui/react/combobox';
import { Check, ChevronDown } from 'lucide-react';
import { cn } from 'cn';
import type { ComponentProps, ReactNode } from 'react';
import { Button } from './button';
import { fieldStyles } from './field-styles';
import { menuItemClass, menuPopupClass } from './dropdown-menu';

export const Combobox = Primitive.Root;
export const ComboboxList = Primitive.List;
export function ComboboxEmpty(props: ComponentProps<typeof Primitive.Empty>) {
  return <Primitive.Empty data-slot="combobox-empty" {...props}/>;
}

export function ComboboxTrigger({ children, ...props }: ComponentProps<typeof Primitive.Trigger>) {
  return <Primitive.Trigger {...props} render={<Button size="small" variant="ghost" />}>
    {children}<ChevronDown aria-hidden="true"/>
  </Primitive.Trigger>;
}

export function ComboboxContent({ children }: { children: ReactNode }) {
  return <Primitive.Portal>
    <Primitive.Positioner sideOffset={4} className="z-50">
      <Primitive.Popup className={cn(menuPopupClass, 'base-combobox-popup')}
        onClick={event => event.stopPropagation()} onKeyDown={event => event.stopPropagation()}>
        {children}
      </Primitive.Popup>
    </Primitive.Positioner>
  </Primitive.Portal>;
}

export function ComboboxInput(props: ComponentProps<typeof Primitive.Input>) {
  return <Primitive.Input {...props} className={cn(fieldStyles, 'base-combobox-input')} />;
}

export function ComboboxItem({ children, ...props }: ComponentProps<typeof Primitive.Item>) {
  return <Primitive.Item {...props} className={menuItemClass}>
    {children}<Primitive.ItemIndicator className="base-choice-indicator"><Check aria-hidden="true"/></Primitive.ItemIndicator>
  </Primitive.Item>;
}
