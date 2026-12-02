import type { ComponentProps } from 'react';
import { Button } from './button';

export function Breadcrumb(props: ComponentProps<'nav'>) {
  return <nav aria-label="Breadcrumb" {...props} className={`breadcrumb ${props.className ?? ''}`} />;
}

export function BreadcrumbList(props: ComponentProps<'ol'>) {
  return <ol {...props} className={`breadcrumb-list ${props.className ?? ''}`} />;
}

export function BreadcrumbItem(props: ComponentProps<'li'>) {
  return <li {...props} className={`breadcrumb-item ${props.className ?? ''}`} />;
}

export function BreadcrumbLink(props: ComponentProps<typeof Button>) {
  return <Button variant="ghost" size="small" {...props} className={`breadcrumb-link ${props.className ?? ''}`} />;
}

export function BreadcrumbSeparator(props: ComponentProps<'li'>) {
  return <li aria-hidden="true" {...props} className={`breadcrumb-separator ${props.className ?? ''}`} />;
}

export function BreadcrumbPage(props: ComponentProps<'span'>) {
  return <span aria-current="page" {...props} className={`breadcrumb-page ${props.className ?? ''}`} />;
}
