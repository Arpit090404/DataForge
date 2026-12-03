import { Button } from './button';
import { ToggleGroup as Root } from '@base-ui/react/toggle-group';
import { Toggle } from '@base-ui/react/toggle';
import { cn } from 'cn';
import type { ComponentProps } from 'react';

export function ToggleGroup(props: ComponentProps<typeof Root>) {
  return <Root {...props} className={cn('ui-toggle-group', props.className)} />;
}

export function ToggleGroupItem(props: ComponentProps<typeof Toggle>) {
  return <Toggle {...props} render={<Button variant="ghost" size="small"/>} className={cn('ui-toggle-group-item', props.className)} />;
}
