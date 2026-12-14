import { Progress as Primitive } from '@base-ui/react/progress';
import type { ComponentProps } from 'react';
import { cn } from 'cn';

export function Progress({ children, className, ...props }: ComponentProps<typeof Primitive.Root>) {
  return <Primitive.Root {...props} data-slot="progress" className={cn('grid gap-2', className)}>
    {children}
    <Primitive.Track data-slot="progress-track" className="h-0.5 overflow-hidden rounded-full bg-[var(--color-border)]">
      <Primitive.Indicator data-slot="progress-indicator" className="h-full bg-[var(--color-success)]"/>
    </Primitive.Track>
  </Primitive.Root>;
}

export const ProgressLabel = Primitive.Label;
