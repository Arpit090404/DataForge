import { useEffect, useState } from 'react';
import { Gauge, RefreshCw, Settings } from 'lucide-react';
import { Button, IconButton } from '@/components/ui/button';
import { Popover, PopoverContent, PopoverTitle, PopoverTrigger } from '@/components/ui/popover';
import { Progress } from '@/components/ui/progress';
import { Separator } from '@/components/ui/separator';
import { refreshCodexCapabilities, useCodexCapabilities } from './codexCapabilities';
import type { CodexDiagnostic } from './aiProvidersStatus';
import './codex-usage.css';

const localTime = new Intl.DateTimeFormat(undefined, {
  year: 'numeric', month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit', second: '2-digit', timeZoneName: 'short',
});

function Timestamp({ milliseconds }: { milliseconds: number }) {
  return <time dateTime={new Date(milliseconds).toISOString()}>{localTime.format(milliseconds)}</time>;
}

function UsageWindow({ label, usage }: { label: string; usage?: CodexDiagnostic['usage_windows'][number] }) {
  const reset = usage ? usage.resets_at * 1000 : NaN;
  const hasReset = reset > 0 && Number.isFinite(new Date(reset).getTime());
  const [, setExpired] = useState(0);
  useEffect(() => {
    const delay = reset - Date.now();
    if (!hasReset || delay <= 0 || delay > 2_147_483_647) return;
    const timer = window.setTimeout(() => setExpired(reset), delay);
    return () => window.clearTimeout(timer);
  }, [reset, hasReset]);
  const stale = hasReset && reset <= Date.now();
  const remaining = usage && Number.isFinite(usage.used_percent) && usage.used_percent >= 0 && usage.used_percent <= 100
    ? Number((100 - usage.used_percent).toFixed(2)) : null;
  return <div className="grid gap-[var(--space-1)]">
    <div className="flex justify-between gap-[var(--space-2)]">
      <strong>{label}</strong>
      {stale ? 'Stale · Refresh usage' : remaining === null ? 'Unavailable' : `${remaining}% remaining`}
    </div>
    {!stale && remaining !== null && <Progress aria-label={`${label} remaining`} value={remaining}/>}
    {usage && <p>{hasReset ? <>{stale ? 'Reset' : 'Resets'} <Timestamp milliseconds={reset}/></> : 'Reset time unavailable'}</p>}
  </div>;
}

export default function CodexUsage({ onOpenProviders }: { onOpenProviders: () => void }) {
  const [open, setOpen] = useState(false);
  const { diagnostic, error, loading, lastSuccessfulRefresh } = useCodexCapabilities();
  const connected = diagnostic?.installed && diagnostic.authentication === 'chatgpt' && diagnostic.route === 'native_chatgpt';
  const windows = connected ? diagnostic.usage_windows.filter(row => row.limit_id === 'codex') : [];
  const reasons = diagnostic?.blocking_reasons ?? [];
  const status = error ? lastSuccessfulRefresh ? 'Status stale. Refresh failed.' : 'Usage unavailable. Refresh failed.'
    : !diagnostic && loading ? 'Checking usage…'
    : diagnostic && (!diagnostic.installed || diagnostic.authentication === 'signed_out') ? 'Codex disconnected'
    : !connected || !windows.length ? 'Codex usage unavailable'
    : reasons.includes('usage_stale') ? 'Usage stale. Refresh to check current limits.' : '';
  return <Popover open={open} onOpenChange={setOpen}>
    <PopoverTrigger render={<IconButton label="Codex usage"><Gauge aria-hidden="true"/></IconButton>}/>
    <PopoverContent className="codex-usage">
      <div className="flex items-center justify-between">
        <PopoverTitle>Codex usage</PopoverTitle>
        <Button variant="ghost" size="xs" loading={loading} onClick={() => void refreshCodexCapabilities()}>
          <RefreshCw aria-hidden="true"/>{loading ? 'Refreshing…' : 'Refresh'}
        </Button>
      </div>
      {status && <div role="status">{status}</div>}
      {connected && <>
        <UsageWindow label="5 hours" usage={windows.find(row => row.duration_minutes === 300)}/>
        <UsageWindow label="7 days" usage={windows.find(row => row.duration_minutes === 10080)}/>
        <Separator/>
        <div>
          {reasons.includes('purchased_credits_available') && <div>Purchased credits available</div>}
          <div>Credit-use permission not reported by Codex</div>
        </div>
      </>}
      <div>
        <p>Last successful status refresh</p>
        {lastSuccessfulRefresh ? <Timestamp milliseconds={lastSuccessfulRefresh}/> : 'Unavailable'}
      </div>
      <Button size="small" onClick={() => { setOpen(false); onOpenProviders(); }}>
        <Settings aria-hidden="true"/>AI Providers settings
      </Button>
    </PopoverContent>
  </Popover>;
}
