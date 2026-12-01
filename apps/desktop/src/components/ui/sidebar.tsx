import type { ComponentProps } from 'react';
import { Button } from './button';

export function Sidebar(props: ComponentProps<'aside'>) {
  return <aside {...props} className={`left-sidebar ${props.className ?? ''}`} />;
}

export function SidebarHeader(props: ComponentProps<'div'>) {
  return <div {...props} className={`sidebar-header ${props.className ?? ''}`} />;
}

export function SidebarContent(props: ComponentProps<'div'>) {
  return <div {...props} className={`sidebar-content ${props.className ?? ''}`} />;
}

export function SidebarGroup(props: ComponentProps<'div'>) {
  return <div {...props} className={`sidebar-group ${props.className ?? ''}`} />;
}

export function SidebarMenu(props: ComponentProps<'ul'>) {
  return <ul {...props} className={`sidebar-menu ${props.className ?? ''}`} />;
}

export function SidebarMenuItem(props: ComponentProps<'li'>) {
  return <li {...props} className={`sidebar-menu-item ${props.className ?? ''}`} />;
}

export function SidebarMenuButton(props: ComponentProps<typeof Button>) {
  return <Button variant="ghost" size="small" {...props} className={`sidebar-menu-button ${props.className ?? ''}`} />;
}

export function SidebarMenuSub(props: ComponentProps<'ul'>) {
  return <ul {...props} className={`sidebar-menu-sub ${props.className ?? ''}`} />;
}

export function SidebarMenuSubItem(props: ComponentProps<'li'>) {
  return <li {...props} className={`sidebar-menu-sub-item ${props.className ?? ''}`} />;
}
