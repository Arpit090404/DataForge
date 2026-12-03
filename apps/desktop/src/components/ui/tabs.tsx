import type { ComponentProps } from 'react';
import { Button } from './button';
import { Tabs as TabsPrimitive } from '@base-ui/react/tabs';

export const Tabs = TabsPrimitive.Root;
export const TabsList = TabsPrimitive.List;
export function TabsTrigger(props: ComponentProps<typeof TabsPrimitive.Tab>) {
  return <TabsPrimitive.Tab {...props} render={<Button variant="ghost" size="small"/>}/>;
}
export const TabsContent = TabsPrimitive.Panel;
