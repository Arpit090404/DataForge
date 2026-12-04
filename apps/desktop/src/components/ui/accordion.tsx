import { Accordion as Primitive } from '@base-ui/react/accordion';
import { ChevronDown } from 'lucide-react';
import type { ReactNode } from 'react';
import { Button } from './button';

export const Accordion = Primitive.Root;
export const AccordionItem = Primitive.Item;

export function AccordionTrigger({ children }: { children: ReactNode }) {
  return <Primitive.Header className="ui-accordion-heading">
    <Primitive.Trigger render={<Button variant="ghost" size="small"/>} className="ui-accordion-trigger">
      {children}<ChevronDown aria-hidden="true"/>
    </Primitive.Trigger>
  </Primitive.Header>;
}

export function AccordionContent({ children }: { children: ReactNode }) {
  return <Primitive.Panel className="ui-accordion-panel">{children}</Primitive.Panel>;
}
