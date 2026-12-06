import { useState } from 'react';
import { createRoot } from 'react-dom/client';
import '@fontsource-variable/inter';
import '../src/tailwind.css';
import '../src/styles.css';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '../src/components/ui/tabs';
import { LayoutDashboard, MessageSquare, NotebookPen } from 'lucide-react';

type Mode = 'Chat' | 'Notebook' | 'Dashboard';
const modes = [
  { value: 'Chat', icon: MessageSquare },
  { value: 'Notebook', icon: NotebookPen },
  { value: 'Dashboard', icon: LayoutDashboard },
] as const;

function Preview() {
  const [mode, setMode] = useState<Mode>('Chat');
  return <Tabs value={mode} onValueChange={value => setMode(value as Mode)} className="app-shell">
    <header className="topbar">
      <div className="titlebar-drag"/>
      <TabsList variant="line" className="mode-switch" aria-label="Workspace mode">
        {modes.map(({ value, icon: Icon }) => <TabsTrigger key={value} value={value}><Icon aria-hidden="true"/>{value}</TabsTrigger>)}
      </TabsList>
      <div className="titlebar-drag"/>
    </header>
    <main className="main-workspace">
      <TabsContent value="Chat" keepMounted className="workspace-panel"><label>Chat draft<input aria-label="Chat draft" defaultValue="Kept across modes"/></label></TabsContent>
      <TabsContent value="Notebook" keepMounted className="workspace-panel"><p>Notebook panel</p></TabsContent>
      <TabsContent value="Dashboard" keepMounted className="workspace-panel"><p>Dashboard panel</p></TabsContent>
    </main>
  </Tabs>;
}

createRoot(document.getElementById('root')!).render(<Preview/>);
