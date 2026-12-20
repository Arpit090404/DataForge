import { ScrollArea as ScrollAreaPrimitive } from '@base-ui/react/scroll-area';
import { cn } from 'cn';

export function ScrollArea({ children, className, ...props }: ScrollAreaPrimitive.Root.Props) {
  return <ScrollAreaPrimitive.Root data-slot="scroll-area" className={cn('ui-scroll-area', className)} {...props}>
    <ScrollAreaPrimitive.Viewport data-slot="scroll-area-viewport">
      <ScrollAreaPrimitive.Content style={{ minWidth: 0 }}>{children}</ScrollAreaPrimitive.Content>
    </ScrollAreaPrimitive.Viewport>
    <ScrollAreaPrimitive.Scrollbar data-slot="scroll-area-scrollbar" orientation="vertical">
      <ScrollAreaPrimitive.Thumb data-slot="scroll-area-thumb"/>
    </ScrollAreaPrimitive.Scrollbar>
  </ScrollAreaPrimitive.Root>;
}
