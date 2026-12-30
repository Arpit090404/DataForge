import { X } from 'lucide-react';
import { IconButton } from '@/components/ui/button';
import { Dialog, DialogBody, DialogContent, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { ChoiceSelect } from '@/components/ui/select';
import { effortLabel } from './aiProvidersStatus';
import { useCodexCapabilities } from './codexCapabilities';

export default function ChatSettings({ onClose }: { onClose: () => void }) {
  const { loading, models, model, configuration, chooseModel, chooseEffort, issue, error } = useCodexCapabilities();
  return <Dialog open onOpenChange={open => { if (!open) onClose(); }}>
    <DialogContent>
      <DialogHeader><DialogTitle>Chat</DialogTitle><IconButton label="Close Chat settings" onClick={onClose}><X/></IconButton></DialogHeader>
      <DialogBody>
        <section className="ai-provider-section" aria-labelledby="new-chat-heading">
          <h3 id="new-chat-heading">New conversation defaults</h3>
          <div className="ai-provider-grid ai-provider-fields">
            <div><label className="field-label" htmlFor="default-chat-model">Default Chat model</label>
              <ChoiceSelect id="default-chat-model" size="small" value={model?.model ?? ''} disabled={loading || !models.length}
                items={models.map(item => ({ value: item.model, label: item.display_name }))}
                placeholder={models.length ? 'Choose model' : 'Unavailable'} onValueChange={chooseModel}/>
            </div>
            <div><label className="field-label" htmlFor="default-chat-effort">Default reasoning effort</label>
              <ChoiceSelect id="default-chat-effort" size="small" disabled={loading || !model?.guarded_efforts.length}
                value={model?.guarded_efforts.includes(configuration?.effort ?? '') ? configuration!.effort : ''}
                items={(model?.guarded_efforts ?? []).map(value => ({ value, label: effortLabel(value, model) }))}
                placeholder="Choose effort" onValueChange={chooseEffort}/>
            </div>
          </div>
          <p className="ai-provider-notice" role="status">{error || (!loading && issue) || 'Existing conversations keep their own model and reasoning effort.'}</p>
        </section>
      </DialogBody>
    </DialogContent>
  </Dialog>;
}
