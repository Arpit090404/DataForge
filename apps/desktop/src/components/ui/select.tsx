import { Button } from './button';
import { Select as SelectPrimitive } from '@base-ui/react/select';
import { Check, ChevronDown } from 'lucide-react';
import type { ComponentProps } from 'react';
import { menuItemClass, menuPopupClass } from './dropdown-menu';
import { cn } from 'cn';
import { forwardRef, type SelectHTMLAttributes } from 'react';
import { fieldStyles } from './field-styles';

export const Select = forwardRef<HTMLSelectElement, SelectHTMLAttributes<HTMLSelectElement>>(function Select({ className = '', ...props }, ref) {
  return <select ref={ref} data-slot="select" className={cn(fieldStyles, 'ui-select h-[var(--control-height-default)] px-[var(--space-3)]', className)} {...props} />;
});

export const SelectRoot = SelectPrimitive.Root;
export const SelectValue = SelectPrimitive.Value;

export function SelectTrigger({ className, children, size = 'default', ...props }: ComponentProps<typeof SelectPrimitive.Trigger> & { size?: 'default' | 'small' }) {
  return <SelectPrimitive.Trigger {...props} data-slot="select-trigger" render={<Button variant="secondary" size={size}/>} className={cn(fieldStyles, 'base-select-trigger ui-select', className)}>
    {children}<SelectPrimitive.Icon><ChevronDown aria-hidden="true"/></SelectPrimitive.Icon>
  </SelectPrimitive.Trigger>;
}

export function SelectContent({ children }: { children: React.ReactNode }) {
  return <SelectPrimitive.Portal>
    <SelectPrimitive.Positioner align="start" alignItemWithTrigger={false} sideOffset={4} className="z-[70]">
      <SelectPrimitive.Popup className={cn(menuPopupClass, 'base-select-popup')} onClick={event => event.stopPropagation()} onKeyDown={event => event.stopPropagation()}>
        <SelectPrimitive.List><SelectPrimitive.Group>{children}</SelectPrimitive.Group></SelectPrimitive.List>
      </SelectPrimitive.Popup>
    </SelectPrimitive.Positioner>
  </SelectPrimitive.Portal>;
}

type Choice = { value: string; label: string; disabled?: boolean };

export function ChoiceSelect({ items, value, onValueChange, disabled, placeholder, ...trigger }:
  Pick<ComponentProps<typeof SelectTrigger>, 'id' | 'aria-label' | 'aria-describedby' | 'className' | 'size'> & {
    items: Choice[]; value: string; onValueChange: (value: string) => void; disabled?: boolean; placeholder?: string;
  }) {
  return <SelectRoot items={items} value={value || null} disabled={disabled} onValueChange={next => { if (next !== null) onValueChange(next); }}>
    <SelectTrigger {...trigger}><SelectValue placeholder={placeholder}/></SelectTrigger>
    <SelectContent>{items.map(item => <SelectItem key={item.value} value={item.value} disabled={item.disabled}>{item.label}</SelectItem>)}</SelectContent>
  </SelectRoot>;
}

export function SelectItem({ children, ...props }: ComponentProps<typeof SelectPrimitive.Item>) {
  return <SelectPrimitive.Item {...props} className={menuItemClass}>
    <SelectPrimitive.ItemText data-slot="select-item-text">{children}</SelectPrimitive.ItemText>
    <SelectPrimitive.ItemIndicator className="base-choice-indicator"><Check aria-hidden="true"/></SelectPrimitive.ItemIndicator>
  </SelectPrimitive.Item>;
}
