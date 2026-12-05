import { cva, type VariantProps } from 'class-variance-authority';
import { cn } from 'cn';
import { forwardRef, type ComponentPropsWithRef } from 'react';

const badgeVariants = cva('inline-flex items-center rounded-[var(--radius-small)] border px-[var(--space-2)] py-[var(--space-1)] text-[length:var(--font-size-meta)] leading-none', {
  variants: {
    variant: {
      outline: 'border-[var(--color-border)] text-[var(--color-text-secondary)]',
      active: 'border-[var(--color-border)] text-[var(--color-accent)]',
      ready: 'border-[var(--color-success-border)] text-[var(--color-success)]',
      changed: 'border-[var(--color-warning-border)] text-[var(--color-warning)]',
      missing: 'border-[var(--color-error-border)] text-[var(--color-error)]',
    },
  },
  defaultVariants: { variant: 'outline' },
});

type BadgeProps = ComponentPropsWithRef<'span'> & VariantProps<typeof badgeVariants>;

export const Badge = forwardRef<HTMLSpanElement, BadgeProps>(function Badge({ variant, className, ...props }, ref) {
  return <span ref={ref} data-slot="badge" data-variant={variant ?? 'outline'} className={cn(badgeVariants({ variant }), className)} {...props}/>;
});
