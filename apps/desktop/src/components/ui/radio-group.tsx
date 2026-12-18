import { Radio } from '@base-ui/react/radio';
import { RadioGroup as Primitive } from '@base-ui/react/radio-group';

export const RadioGroup = Primitive;

export function RadioGroupItem(props: Radio.Root.Props) {
  return <Radio.Root className="ui-radio" {...props}>
    <Radio.Indicator className="ui-radio-indicator"/>
  </Radio.Root>;
}
