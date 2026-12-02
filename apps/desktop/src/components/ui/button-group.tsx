import type { ComponentProps } from 'react';

export function ButtonGroup(props: ComponentProps<'div'>) {
  return <div role="group" {...props} className={`button-group ${props.className ?? ''}`} />;
}
