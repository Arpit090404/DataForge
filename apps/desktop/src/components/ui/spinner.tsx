import { LoaderIcon } from 'lucide-react';
import { cn } from 'cn';
import type { ComponentProps } from 'react';

export function Spinner({ className, ...props }: ComponentProps<'svg'>) {
  return <LoaderIcon role="status" aria-label="Loading" className={cn('size-4 animate-spin', className)} {...props}/>;
}
