import { createRoot } from 'react-dom/client';
import '@fontsource-variable/inter';
import '../src/tailwind.css';
import '../src/styles.css';
import CodexUsage from '../src/CodexUsage';

const now = Math.floor(Date.now() / 1000);
const primary = { limit_id: 'codex', window: 'primary', used_percent: 23, duration_minutes: 300, resets_at: now + 10000 };
const secondary = { limit_id: 'codex', window: 'secondary', used_percent: 62, duration_minutes: 10080, resets_at: now + 420000 };
const healthy = {
  installed: true, authentication: 'chatgpt', route: 'native_chatgpt', blocking_reasons: ['purchased_credits_available'],
  usage_windows: [{ ...primary, limit_id: 'other', used_percent: 90 }, secondary, primary],
  catalog_status: 'unavailable', models: [],
};
let response: typeof healthy | null = healthy;
let opened = false;
let probes = 0;
Object.defineProperty(window, '__TAURI_INTERNALS__', { value: { invoke: async (command: string) => {
  if (command !== 'probe_audit_codex_v1') throw Error(command);
  probes++;
  if (!response) throw Error('Fixture probe failed');
  return response;
} } });
createRoot(document.getElementById('root')!).render(
  <header className="topbar"><div className="top-actions">
    <CodexUsage onOpenProviders={() => { opened = true; }}/>
  </div></header>,
);

const pause = () => new Promise(resolve => requestAnimationFrame(resolve));
const popup = () => document.querySelector<HTMLElement>('.codex-usage')!;
const bars = () => [...popup().querySelectorAll('[role="progressbar"]')].map(el => el.getAttribute('aria-valuenow')).join(',');
const click = (name: string) => [...popup().querySelectorAll('button')].find(el => el.innerText.includes(name))!.click();
async function waitFor(check: () => unknown, message: string) {
  for (let i = 0; i < 120; i++) {
    if (check()) return;
    await pause();
  }
  throw Error(message);
}
async function refresh(next: typeof response, text: string, values: string) {
  response = next;
  const before = probes;
  click('Refresh');
  await waitFor(() => probes === before + 1 && popup().innerText.includes(text) && bars() === values, text);
}
async function verify() {
  const trigger = () => document.querySelector<HTMLButtonElement>('[aria-label="Codex usage"]')!;
  await waitFor(() => trigger() && probes, 'Usage trigger');
  trigger().click();
  await waitFor(() => popup() && bars() === '77,38', 'Codex windows and remaining percentages');
  await pause();
  await pause();
  const rect = popup().getBoundingClientRect();
  if (rect.right > innerWidth || rect.left < 0 || rect.top < 0 || rect.bottom > innerHeight ||
      popup().scrollWidth > popup().clientWidth || popup().scrollHeight > popup().clientHeight) throw Error('Clipped usage');
  const times = [...popup().querySelectorAll('time')].map(el => Date.parse(el.dateTime));
  if (times[0] !== primary.resets_at * 1000 || times[1] !== secondary.resets_at * 1000 || !Number.isFinite(times[2])) throw Error('Reset or probe timestamps');
  if (!popup().innerText.includes('Purchased credits available') || !popup().innerText.includes('permission not reported')) throw Error('Credit disclosure');
  await refresh(null, 'Status stale', '');
  if (Date.parse(popup().querySelector('time')!.dateTime) !== times[2]) throw Error('Failed probe advanced last success');
  await refresh({ ...healthy, authentication: 'signed_out' }, 'Codex disconnected', '');
  await refresh({ ...healthy, usage_windows: [] }, 'Codex usage unavailable', '');
  await refresh({ ...healthy, usage_windows: [{ ...primary, resets_at: now - 1 }, secondary] }, 'Stale', '38');
  await refresh({ ...healthy, usage_windows: [primary] }, 'Unavailable', '77');
  await refresh(healthy, '38% remaining', '77,38');
  click('AI Providers settings');
  await waitFor(() => opened && !popup(), 'Settings navigation');
  trigger().click();
  await waitFor(() => popup() && bars() === '77,38', 'Reopen');
  await pause();
  await pause();
}
if (new URLSearchParams(location.search).has('verify')) verify().then(() => {
  document.documentElement.dataset.verification = 'passed';
}, error => {
  document.documentElement.dataset.failure = String(error);
  document.documentElement.dataset.verification = 'failed';
});
