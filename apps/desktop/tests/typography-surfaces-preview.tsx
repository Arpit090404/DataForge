import { useState } from 'react';
import { createRoot } from 'react-dom/client';
import '@fontsource-variable/inter';
import { FileSpreadsheet } from 'lucide-react';
import AIProvidersSettings from '../src/AIProvidersSettings';
import { Badge } from '../src/components/ui/badge';
import { Button } from '../src/components/ui/button';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '../src/components/ui/table';
import '../src/tailwind.css';
import '../src/styles.css';

Object.defineProperty(window, '__TAURI_INTERNALS__', { value: {
  invoke: async (command: string) => {
    if (command === 'get_audit_review_override_v1') return false;
    if (command !== 'probe_audit_codex_v1') throw Error(`Unexpected fixture command: ${command}`);
    return { installed: true, version: '0.172.0', authentication: 'chatgpt', route: 'native_chatgpt',
      restrictive_options_verified: true, global_instructions_present: false, usage_safeguards_passed: true,
      blocking_reasons: [], harness_id: 'synthetic',
      usage_windows: [{ limit_id: 'standard', window: 'primary', used_percent: 21, duration_minutes: 300,
        resets_at: 1800000000 }],
      catalog_status: 'reported', models: [{ model: 'synthetic', display_name: 'Synthetic model', is_default: true,
        default_effort: 'low', supported_efforts: ['low'], guarded_efforts: ['low'] }] };
  },
} });

function Preview() {
  const [settings, setSettings] = useState(new URLSearchParams(location.search).has('settings'));
  return <div className="app-shell" style={{ '--sidebar-width': '248px', '--inspector-width': '270px' } as React.CSSProperties}>
    <header className="topbar"><div className="titlebar-brand">DataForge</div><div className="titlebar-drag"/></header>
    <aside className="left-sidebar">
      <div className="sidebar-header"><div className="sidebar-project-name">Retail study</div></div>
      <div className="sidebar-content"><div className="sidebar-group"><ul className="sidebar-menu">
        <li className="sidebar-menu-row"><Button variant="ghost" size="small" className="sidebar-menu-button"><span>Chats</span></Button></li>
        <li className="sidebar-menu-row"><Button variant="ghost" size="small" className="sidebar-menu-button"><span>Sources</span></Button></li>
        <li className="source-item selected"><div className="source-copy"><span className="source-name">Sales.csv</span><span className="source-meta">CSV · 28 KB · registered today</span></div></li>
        <li className="sidebar-menu-row"><Button variant="ghost" size="small" className="sidebar-menu-button"><span>Session Results</span></Button></li>
      </ul></div></div>
    </aside>
    <header className="topbar"><span className="titlebar-drag"/><div className="top-actions">
      <Button size="small" variant="ghost" onClick={() => setSettings(true)}>AI Providers</Button>
    </div></header>
    <div className="body-grid"><main className="main-workspace"><div className="workspace-content">
      <div className="dataset-workspace"><header className="dataset-title-row"><div><span className="eyebrow">DATA EXPLORER</span>
        <h1>Sales.csv</h1><div className="dataset-subtitle"><span>CSV</span><span>28 KB</span><span>3 rows</span></div></div></header>
        <section className="data-section"><div className="content-section-heading"><div><h2>Data preview</h2><p>First rows from the registered source.</p></div><span className="section-tag">CURRENT SOURCE</span></div>
          <div className="table-scroll"><Table><TableHeader><TableRow><TableHead>Region<small>text</small></TableHead><TableHead>Revenue<small>integer</small></TableHead></TableRow></TableHeader>
            <TableBody><TableRow><TableCell>North</TableCell><TableCell>1240</TableCell></TableRow><TableRow><TableCell>South</TableCell><TableCell>980</TableCell></TableRow><TableRow><TableCell>West</TableCell><TableCell>1515</TableCell></TableRow></TableBody></Table></div>
        </section>
        <section className="data-section profile-section"><div className="content-section-heading"><div><h2>Column profile</h2><p>Recorded types and sample statistics.</p></div></div>
          <div className="profile-row"><div className="profile-name"><strong>Revenue</strong><small>integer</small></div><div className="profile-metric"><span>Distinct</span><strong>3</strong></div><div className="profile-metric"><span>Missing</span><strong>0</strong></div></div>
        </section>
      </div>
    </div></main><aside className="inspector"><div className="inspector-header">SOURCE INSPECTOR</div><div className="inspector-body">
      <div className="inspector-source-icon"><FileSpreadsheet/></div><h2>Sales.csv</h2><Badge variant="ready">Ready</Badge>
      <div className="inspector-divider"/><div className="inspector-group"><span className="group-label">SOURCE DETAILS</span><dl>
        <div><dt>Format</dt><dd>CSV</dd></div><div><dt>Size</dt><dd>28 KB</dd></div><div><dt>Registered</dt><dd>Today, 3:30 PM</dd></div>
      </dl><div className="path-block">C:\Data\Retail\Sales.csv</div></div><div className="inspector-divider"/>
      <div className="inspector-group"><span className="group-label">COLUMNS · 2</span><div className="inspector-columns"><div><span>Region</span><small>text</small></div><div><span>Revenue</span><small>integer</small></div></div></div>
    </div></aside></div>
    {settings && <AIProvidersSettings onClose={() => setSettings(false)}/>}
  </div>;
}

createRoot(document.getElementById('root')!).render(<Preview/>);
