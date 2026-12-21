import { Checkbox as Primitive } from '@base-ui/react/checkbox';
import { Check } from 'lucide-react';

export function Checkbox(props: Primitive.Root.Props) {
  return <Primitive.Root data-slot="checkbox" className="ui-checkbox" {...props}>
    <Primitive.Indicator><Check aria-hidden="true"/></Primitive.Indicator>
  </Primitive.Root>;
}
