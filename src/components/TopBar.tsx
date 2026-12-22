import { AppWindow, ChevronDown, MonitorSpeaker, Pin, Plus, Settings, Minus, Phone, SlidersHorizontal, VolumeX } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';
import { api } from '../lib/api';
import { dbToPos, fmtDb, posToDb, roundTo } from '../lib/db';
import { useStore } from '../lib/store';
import { t } from '../lib/i18n';
import { isWindows } from '../lib/platform';
import { useUi } from '../lib/ui';
import type { AudioApp, ViewId } from '../lib/types';
import { LedMeter } from './LedMeter';
import { MediaBar } from './MediaBar';
import { NARROW_PX, WIDE_HEADER_PX, useWidth } from '../lib/layout';
import { Slider } from './Slider';
import { tint } from '../lib/style';

const ZERO_DB = dbToPos(0);

function AppAvatar({ app }: { app: AudioApp }) {
  if (app.icon) return <img src={app.icon} alt="" width={20} height={20} />;
  return <span className="grid h-5 w-5 place-items-center rounded bg-inset text-[11px] font-semibold text-mute">{app.name.slice(0, 1).toUpperCase()}</span>;
}

function SourcePicker({ className = '' }: { className?: string }) {
  const source = useStore((s) => s.s?.source);
  const setSource = useStore((s) => s.setSource);
  const [open, setOpen] = useState(false);
  const [apps, setApps] = useState<AudioApp[] | null>(null);
  const box = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    setApps(null);
    api.listApps().then(setApps).catch(() => setApps([]));
    const h = (e: PointerEvent) => !box.current?.contains(e.target as Node) && setOpen(false);
    window.addEventListener('pointerdown', h);
    return () => window.removeEventListener('pointerdown', h);
  }, [open]);

  const isSystem = !source || source.kind === 'system';
  const label = isSystem ? t('Tout le son du PC') : source.name;

  const Row = ({ selected, onPick, children }: { selected: boolean; onPick: () => void; children: React.ReactNode }) => (
    <button type="button" role="option" aria-selected={selected} onClick={() => { onPick(); setOpen(false); }}
      className={`flex w-full items-center gap-2.5 px-3 py-1.5 text-left hover:bg-raise ${selected ? 'font-semibold' : ''}`}>
      {children}
      {selected && <span className="ml-auto text-[11px]">✓</span>}
    </button>
  );

  return (
    <div ref={box} className={`relative min-w-0 ${className}`}>
      <div className="legend mb-1">{t('Source du son')}</div>
      <button type="button" aria-haspopup="listbox" aria-expanded={open} onClick={() => setOpen((o) => !o)} className="key flex w-full items-center gap-2 !px-2 text-left">
        {isSystem ? <MonitorSpeaker size={14} className="shrink-0" /> : <AppWindow size={14} className="shrink-0" />}
        <span className="min-w-0 flex-1 truncate">{label}</span>
        <ChevronDown size={13} className="shrink-0" />
      </button>
      {open && (
        <div role="listbox" className="toast-in absolute left-0 top-full z-30 mt-1 w-[min(320px,calc(100vw-24px))] overflow-hidden rounded-md border border-rule bg-panel" style={{ boxShadow: '0 8px 24px rgba(0,0,0,0.25)' }}>
          <Row selected={isSystem} onPick={() => setSource({ kind: 'system' })}>
            <MonitorSpeaker size={18} className="text-mute" />
            <span className="text-[13px]">{t('Tout le son du PC')}</span>
          </Row>
          <div className="legend border-t border-line px-3 pb-1 pt-2">{t('Applications qui jouent du son')}</div>
          <div className="max-h-52 overflow-y-auto pb-1">
            {apps === null && <div className="px-3 py-2 text-[12px] text-mute">{t('Recherche…')}</div>}
            {apps?.length === 0 && <div className="px-3 py-2 text-[12px] text-mute">{t('Aucune application ne produit de son.')}</div>}
            {apps?.map((a) => (
              <Row key={a.pid} selected={!isSystem && source?.kind === 'app' && source.pid === a.pid} onPick={() => setSource({ kind: 'app', pid: a.pid, name: a.name })}>
                <AppAvatar app={a} />
                <span className="truncate text-[13px]">{a.name}</span>
                {a.active && <span className="h-[7px] w-[7px] rounded-full bg-ok" title={t('Joue en ce moment')} />}
              </Row>
            ))}
          </div>
          <div className="border-t border-line px-3 py-2 text-[11.5px] leading-snug text-dim">{t("Mode application : le reste du son (Discord, notifications) n'est pas diffusé, et l'application reste audible sur le PC.")}</div>
        </div>
      )}
    </div>
  );
}

function MasterBlock({ className = '' }: { className?: string }) {
  const masterDb = useStore((s) => s.s?.masterDb ?? 0);
  const muted = useStore((s) => s.s?.masterMute ?? false);
  const setMaster = useStore((s) => s.setMaster);
  const setMasterMute = useStore((s) => s.setMasterMute);
  const callApp = useStore((s) => s.s?.callApp ?? null);
  const duckDb = useStore((s) => s.s?.settings.duckDb ?? 0);
  const callHint = callApp ? t('Appel en cours ({app}) : musique baissée de {db} dB', { app: callApp, db: duckDb }) : t('Appel en cours : musique baissée de {db} dB', { db: duckDb });
  return (
    <div className={className}>
      <div className="mb-0.5 flex items-center justify-between gap-2">
        <span className="legend">{t('Volume général')}</span>
        <span className="flex items-center gap-1.5">
          {callApp !== null && <span role="status" className="num flex items-center gap-1 whitespace-nowrap text-[11px]" style={{ color: 'var(--c-warn)' }} title={callHint} aria-label={callHint}><Phone size={11} /> −{duckDb} dB</span>}
          <button type="button" className="key key-icon grid !h-[20px] !w-[22px] place-items-center" style={tint('var(--c-bad)')} data-on={muted} aria-pressed={muted}
            title={muted ? t('Rétablir le son de toutes les enceintes (M)') : t('Couper toutes les enceintes (M)')} aria-label={t('Couper toutes les enceintes')} onClick={() => setMasterMute(!muted)}>
            <VolumeX size={12} />
          </button>
          <span className={`num text-[12.5px] font-semibold ${muted ? 'text-bad line-through' : ''}`}>{fmtDb(masterDb)} dB</span>
        </span>
      </div>
      <Slider label={t('Volume général')} value={dbToPos(masterDb)} mark={ZERO_DB} onChange={(v) => setMaster(roundTo(posToDb(v), 0.5))} onReset={() => setMaster(0)} controlId="master:volumeDb" />
      <div className="-mt-0.5"><LedMeter source="master" height={5} orientation="horizontal" /></div>
    </div>
  );
}

function SceneBar() {
  const scenes = useStore((s) => s.s?.scenes ?? []);
  const applyScene = useStore((s) => s.applyScene);
  const say = useStore((s) => s.say);
  const [adding, setAdding] = useState(false);
  const [name, setName] = useState('');
  const [armedDelete, setArmedDelete] = useState<string | null>(null);

  const save = async () => {
    const n = name.trim();
    setAdding(false);
    setName('');
    if (!n) return;
    await api.saveScene(n);
    useStore.getState().apply(await api.getState());
    say(t('Mix « {name} » enregistré : enceintes actives et tous les réglages.', { name: n }));
  };

  return (
    <div className="flex items-center gap-1.5 overflow-x-auto py-1" role="group" aria-label={t('Scènes')}>
      <span className="legend shrink-0">{t('Scènes')}</span>
      {scenes.map((sc, i) => (
        <div key={sc.id} className="group relative shrink-0">
          <button type="button" onClick={() => void applyScene(sc.id)} className="key !h-[26px]" title={i < 9 ? t('Rappeler ce mix (touche {n})', { n: i + 1 }) : undefined}>{sc.name}</button>
          <button
            type="button"
            aria-label={armedDelete === sc.id ? t('Confirmer la suppression de {name}', { name: sc.name }) : t('Supprimer {name}', { name: sc.name })}
            onClick={async () => {
              if (armedDelete !== sc.id) {
                setArmedDelete(sc.id);
                window.setTimeout(() => setArmedDelete((a) => (a === sc.id ? null : a)), 2500);
                return;
              }
              await api.deleteScene(sc.id);
              useStore.getState().apply(await api.getState());
              setArmedDelete(null);
            }}
            className={`absolute -right-1.5 -top-1.5 grid h-4 w-4 place-items-center rounded-full border border-rule text-[10px] leading-none transition ${armedDelete === sc.id ? 'bg-bad text-white opacity-100' : 'bg-panel opacity-0 group-hover:opacity-100'}`}
          >
            ×
          </button>
        </div>
      ))}
      {adding ? (
        <input autoFocus value={name} maxLength={40} placeholder={t('Nom du mix')} onChange={(e) => setName(e.target.value)}
          onKeyDown={(e) => { if (e.key === 'Enter') void save(); if (e.key === 'Escape') { setAdding(false); setName(''); } }}
          onBlur={() => void save()} className="field !w-36 shrink-0 !py-[3px]" />
      ) : (
        <button type="button" onClick={() => setAdding(true)} className="key flex shrink-0 items-center gap-1 !h-[26px]" title={t('Enregistrer les enceintes actives et tous les réglages')}>
          <Plus size={12} /> {t('Enregistrer le mix')}
        </button>
      )}
    </div>
  );
}

const TABS: Array<{ id: ViewId; label: string }> = [
  { id: 'rooms', label: 'Pièces' },
  { id: 'plan', label: 'Plan' },
  { id: 'console', label: 'Console' },
];

function Title() {
  return <div data-tauri-drag-region className="pointer-events-none text-[15px] font-semibold">Rezo</div>;
}

const iconBtn = 'key key-icon grid !h-7 !w-7 place-items-center';

function Actions({ compact }: { compact: boolean }) {
  const open = useUi((u) => u.open);
  const pinned = useStore((s) => s.s?.pinned ?? false);
  const setPinned = useStore((s) => s.setPinned);
  return (
    <div className="flex shrink-0 items-center gap-1">
      <button type="button" onClick={() => open({ type: 'add' })} className="key key-primary flex items-center gap-1.5 !h-7" title={t('Ajouter un appareil')}>
        <Plus size={13} /> {compact ? <span className="sr-only">{t('Ajouter un appareil')}</span> : t('Ajouter un appareil')}
      </button>
      {isWindows && <button type="button" aria-label={t('Mixeur audio')} title={t('Mixeur audio : sorties filaires / Bluetooth et volume par application')} onClick={() => void api.openMixer()} className={iconBtn}><SlidersHorizontal size={14} /></button>}
      <button type="button" aria-label={t('Réglages')} title={t('Réglages')} onClick={() => open({ type: 'settings' })} className={iconBtn}><Settings size={14} /></button>
      <button type="button" aria-label={pinned ? t('Désépingler la fenêtre') : t('Épingler la fenêtre')} aria-pressed={pinned} data-on={pinned}
        title={pinned ? t('Épinglée : la fenêtre reste au premier plan. Cliquez pour la libérer.') : t('Épingler : la fenêtre reste au premier plan et ne se masque plus quand elle perd le focus')}
        onClick={() => setPinned(!pinned)} className={iconBtn}>
        <Pin size={15} strokeWidth={2} fill={pinned ? 'currentColor' : 'none'} className={pinned ? '' : 'rotate-45'} />
      </button>
      <button type="button" aria-label={t('Réduire dans la zone de notification')} title={t('Réduire dans la zone de notification')} onClick={() => void api.hideWindow()} className={iconBtn}><Minus size={14} /></button>
    </div>
  );
}

function Tabs() {
  const view = useStore((s) => s.view);
  const setView = useStore((s) => s.setView);
  return (
    <nav className="flex gap-1" role="tablist" aria-label={t('Vues')}>
      {TABS.map(({ id, label }) => (
        <button key={id} type="button" role="tab" aria-selected={view === id} onClick={() => setView(id)}
          className={`border-b-2 px-2.5 py-2 text-[13.5px] transition-colors min-[480px]:px-3 ${view === id ? 'border-ink font-semibold' : 'border-transparent text-dim hover:text-ink'}`}>
          {t(label)}
        </button>
      ))}
    </nav>
  );
}

export function TopBar() {
  const width = useWidth();
  const view = useStore((s) => s.view);
  const wide = width >= WIDE_HEADER_PX;
  const media = view !== 'console';

  if (wide) {
    return (
      <header className="shrink-0 border-b border-line bg-panel">
        <div data-tauri-drag-region className="flex items-end gap-5 px-3 pb-1 pt-2">
          <div className="self-center"><Title /></div>
          <SourcePicker className="w-52 shrink-0" />
          <MasterBlock className="w-56 shrink-0" />
          <div className="min-w-0 flex-1"><SceneBar /></div>
          <Tabs />
          {media && <div className="self-center"><MediaBar /></div>}
          <div className="self-center"><Actions compact /></div>
        </div>
      </header>
    );
  }

  return (
    <header className="shrink-0 border-b border-line bg-panel">
      <div data-tauri-drag-region className="flex items-center gap-2 px-3 pb-1 pt-2.5">
        <Title />
        <div data-tauri-drag-region className="flex-1 self-stretch" />
        <Actions compact={width < NARROW_PX} />
      </div>
      <div className="grid grid-cols-1 items-end gap-2 px-3 pb-1.5 pt-1 min-[420px]:grid-cols-2 min-[420px]:gap-4">
        <SourcePicker />
        <MasterBlock />
      </div>
      <div className="px-3"><SceneBar /></div>
      <div className="flex items-center gap-2 px-2">
        <div className="shrink-0"><Tabs /></div>
        {media && <div className="ml-auto flex min-w-0 justify-end pr-1"><MediaBar /></div>}
      </div>
    </header>
  );
}
