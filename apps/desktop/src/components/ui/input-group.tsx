import type { ComponentProps } from 'react';
import { Search } from 'lucide-react';
import { Input } from './input';

export function InputGroup(props: ComponentProps<'div'>) {
  return <div role="group" data-slot="input-group" {...props} className={`input-group ${props.className ?? ''}`} />;
}

export function InputGroupInput(props: ComponentProps<typeof Input>) {
  return <Input {...props} className={`input-group-input ${props.className ?? ''}`} />;
}

export function InputGroupAddon({ align = 'inline-start', ...props }: ComponentProps<'div'> & { align?: 'inline-start' | 'block-end' }) {
  return <div data-slot="input-group-addon" {...props} data-align={align} className={`input-group-addon ${props.className ?? ''}`} />;
}

export function SearchInputGroup({ borderless, className, children, ...props }: ComponentProps<'div'> & { borderless?: boolean }) {
  return <InputGroup {...props} className={`search-input-group ${className ?? ''}`} data-borderless={borderless || undefined}>
    {children}
    <InputGroupAddon><Search size={16} aria-hidden="true"/></InputGroupAddon>
  </InputGroup>;
}
