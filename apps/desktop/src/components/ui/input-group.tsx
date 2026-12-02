import type { ComponentProps } from 'react';
import { Input } from './input';

export function InputGroup(props: ComponentProps<'div'>) {
  return <div {...props} className={`input-group ${props.className ?? ''}`} />;
}

export function InputGroupInput(props: ComponentProps<typeof Input>) {
  return <Input {...props} className={`input-group-input ${props.className ?? ''}`} />;
}

export function InputGroupAddon(props: ComponentProps<'span'>) {
  return <span {...props} className={`input-group-addon ${props.className ?? ''}`} />;
}
