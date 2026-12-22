export type Protocol = 'native' | 'sonos' | 'upnp' | 'web';
export type ChannelMode = 'stereo' | 'mono' | 'left' | 'right';

export interface ChannelParams {
  gainDb: number;
  volumeDb: number;
  mute: boolean;
  solo: boolean;
  lowDb: number;
  midDb: number;
  highDb: number;
  pan: number;
  mode: ChannelMode;
  phaseInvert: boolean;
  delayMs: number;
  bassDb: number;
  presenceDb: number;
  loudness: number;
  width: number;
  compOn: boolean;
  compThreshDb: number;
  compRatio: number;
  compMakeupDb: number;
  gateOn: boolean;
  gateThreshDb: number;
  eqEnabled: boolean;
  eqPreset: string;
  eqGains: number[];
}

export interface Speaker {
  id: string;
  name: string;
  roomId: string;
  protocol: Protocol;
  address: string;
  port: number;
  model?: string | null;
  uuid?: string | null;
  lineIn?: boolean;
  useLineIn?: boolean;
  receiverVolume?: number;
  active: boolean;
  params: ChannelParams;
  running: boolean;
  online: boolean;
  streaming: boolean;
  error?: string | null;
  group?: string | null;
  latencyMs?: number | null;
  deviceVolume?: number | null;
  syncedTo?: string | null;
  net?: NetStats | null;
  color?: string | null;
  icon?: string | null;
  planX?: number | null;
  planY?: number | null;
}

export interface NetStats {
  rttMs: number;
  jitterMs: number;
  lossPct: number;
  samples: number;
}

export type WidgetKind = 'player' | 'volume' | 'rooms' | 'scenes' | 'meter';
export type WidgetLayer = 'top' | 'normal' | 'bottom' | 'desktop';

export interface Widget {
  id: string;
  kind: WidgetKind;
  x?: number | null;
  y?: number | null;
  layer: WidgetLayer;
  opacity: number;
  scale: number;
  locked: boolean;
  clickThrough: boolean;
  visible: boolean;
}

export interface SyncReport {
  grouped: string[];
  delayed: [string, number][];
  ungrouped: string[];
}

export interface Room {
  id: string;
  name: string;
  icon: string;
  color: string;
  volumeDb: number;
  mute: boolean;
  solo: boolean;
}

export type Source = { kind: 'system' } | { kind: 'app'; pid: number; name: string };

export interface Settings {
  udpFrameMs: number;
  bitrateKbps: number;
  redundancy: boolean;
  smartOutput: boolean;
  pinEnginePeriod: boolean;
  keepUiAlive: boolean;
  httpPort: number;
  language: string;
  sonosLowLatency: boolean;
  checkUpdates: boolean;
  fadeMs: number;
  duckCalls: boolean;
  duckDb: number;
}

export interface MediaState {
  available: boolean;
  app: string;
  title: string;
  artist: string;
  playing: boolean;
  positionMs: number;
  durationMs: number;
  canSeek: boolean;
  canNext: boolean;
  canPrevious: boolean;
}

export interface UpdateInfo {
  current: string;
  latest: string;
  available: boolean;
  page: string;
  asset?: string | null;
  size?: number | null;
  canInstall: boolean;
  folder: string;
  notes?: string;
}

export interface MidiBinding {
  control: string;
  status: number;
  data1: number;
}

export interface SceneView {
  id: string;
  name: string;
}

export interface FullState {
  masterDb: number;
  source: Source;
  localPc: boolean;
  speakers: Speaker[];
  rooms: Room[];
  scenes: SceneView[];
  midiMap: MidiBinding[];
  settings: Settings;
  httpPort: number;
  capture: { running: boolean; error?: string | null };
  pcMuted: boolean;
  version: string;
  masterMute: boolean;
  pinned: boolean;
  uiZoom: number;
  widgets: Widget[];
  hasPlanImage: boolean;
  /** Application in a call while the music is lowered for it ('' when its name is unknown). */
  callApp: string | null;
}

export interface AudioApp {
  pid: number;
  name: string;
  exe: string;
  icon?: string | null;
  active: boolean;
}

export interface Meters {
  m: [number, number];
  c: Record<string, [number, number]>;
}

export interface ReceiverInfo {
  url: string;
  qrSvg: string;
  ips: string[];
}

export type ViewId = 'rooms' | 'plan' | 'console';

export type DeviceKind = 'bluetooth' | 'wired' | 'usb' | 'hdmi' | 'network' | 'other';

export interface MixerDevice {
  id: string;
  name: string;
  kind: DeviceKind;
  volume: number;
  mute: boolean;
  default: boolean;
  peak: number;
}

export interface MixerApp {
  key: string;
  name: string;
  icon?: string | null;
  deviceId: string;
  deviceName: string;
  volume: number;
  mute: boolean;
  active: boolean;
  peak: number;
}

export interface MixerState {
  devices: MixerDevice[];
  apps: MixerApp[];
  defaultLocked: boolean;
}
