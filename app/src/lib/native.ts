import { Channel, invoke } from '@tauri-apps/api/core';
import type { Clip, ClipUser, Shared } from './clips';
import type {
  AppSettingsCheck,
  ConflictChoice,
  ConflictDetail,
  ConflictPolicy,
  ConflictSummary,
  Excluded,
  Chosen,
  ExcludeLists,
  ExcludeTree,
  JoinChoice,
  Place,
  RevertMode,
  RevertResult,
  ServerView,
  ShareEntry,
  Compare,
  EntryFiles,
  FileContent,
  HistoryPage,
  ListedFile,
  SyncCheck,
  SyncProblem,
  SyncVersions,
  AffectedFile,
  SyncView,
} from './sync';
import type { ChecksResult, NamedSetting, SettingId, SettingsBackend } from '@3pino/app-kit-web/android';
import { isAndroid as detectAndroid } from '@3pino/app-kit-web/core/platform';
import { installOnAndroid, type InstallStep } from './androidInstall';

export const isAndroid = detectAndroid();

export type ServiceState = 'stopped' | 'starting' | 'running' | 'stopping';
export type CheckLevel = 'ok' | 'warn' | 'bad';

export interface CheckItem {
  level: CheckLevel;
  what: string;
  fix: string;
  /** For runAction; empty: no button. */
  action: string;
  actionLabel: string;
}

export interface Peer {
  name: string;
  online: boolean;
  path: string;
  ip: string;
  /** The full name (`host.tail1234.ts.net`); empty if unknown. */
  dns: string;
  /** What the device runs, as Tailscale says it (`android`, `windows`, ...); empty if unknown. */
  os?: string;
}

export interface TailscaleStatus {
  /** Tailscale's backend state (`Running`, `NeedsLogin`, ...); empty while starting. */
  state: string;
  stateText: string;
  network: string;
  selfName: string;
  selfIps: string[];
  selfDns: string;
  authUrl: string;
  health: string[];
  peers: Peer[];
  error: string;
}

export interface HubStatus {
  state: ServiceState;
  lastError: string;
  coreVersion: string;
  version: string;
  sdk?: number;
  proxyPort: number;
  notifications: boolean;
  batteryUnrestricted: boolean;
  /** Empty: pinohub-<model>. */
  hostname: string;
  /** Also true for a device set up before the first-run setup existed. */
  onboarded: boolean;
  /** Only while the service runs. */
  tailscale: TailscaleStatus | null;
  checks: CheckItem[];
  /** Just started: show "starting", not the problems. */
  settling: boolean;
  /** What the core runs with, or would start with. */
  routing: Routing;
  vpnActive: boolean;
  server: ServerStatus;
}

/** A PC; mirrors the Rust side's (`tunnel/`). */
export interface TunnelStatus {
  enabled: boolean;
  /** `missing`: no core in this build. `conflict`: the OS's Tailscale is running, and the core waits until it stops. */
  state: 'off' | 'missing' | 'starting' | 'login' | 'approval' | 'running' | 'error' | 'conflict';
  hostname: string;
  network: string;
  authUrl: string;
  error: string;
  /**
   * The tun device (every program reaches the tailnet): `off` (no core to make it), `on`, `setup` (Windows:
   * administrator rights are needed), `outdated` (Windows: the core set up before runs, the rights are needed to
   * update it), `unavailable` (see `tunNote`). Empty until it is decided.
   */
  tun: '' | 'off' | 'on' | 'setup' | 'outdated' | 'unavailable';
  tunNote: string;
  selfIp: string;
  selfDns: string;
  peers: Peer[];
}

export interface TunnelOptions {
  /** Empty: `pinohub-<this PC's name>`. */
  hostname: string;
  authKey: string;
  /** Another control server (Headscale); empty: Tailscale's. */
  controlUrl: string;
}

export interface FoundServer {
  name: string;
  url: string;
  /** `ready`: can be used. `old`: older than v0.2.0 (no pinohub's part). `down`: reports a problem. */
  kind: 'ready' | 'old' | 'down';
  /** Empty: it did not say. */
  version: string;
}

export interface FoundServers {
  /** How many online devices were asked. */
  checked: number;
  found: FoundServer[];
}

export interface ServerStatus {
  /** Empty: no server set. */
  url: string;
  /** `off` while the service is stopped (or no server). */
  state: 'off' | 'connecting' | 'connected';
  login: string;
  error: string;
}

export interface Routing {
  adguard: boolean;
  adguardVpn: boolean;
}

export interface HubSettings {
  authKey: string;
  hostname: string;
  controlUrl: string;
  /** Use AdGuard when it is installed (otherwise pinohub is the VPN). */
  useAdguard: boolean;
  proxyPort: number;
  exitEnabled: boolean;
  exitHost: string;
  exitPort: number;
  exitUser: string;
  exitPassword: string;
  powerMode: PowerMode;
  excludedDomains: string;
  adguardPassword: string;
  adguardVpnPassword: string;
  startOnBoot: boolean;
  /** Read when the extra screen opens. */
  displayOrientation: DisplayOrientation;
  /** 3pino Works Server (`http://host:8100`); empty: none. */
  serverUrl: string;
}

export type PowerMode = 'auto' | 'stock' | 'derp' | 'relaxed';

/** `device`: the device's own setting; `auto`: how it is held; `portrait` and `landscape`: that shape. */
export type DisplayOrientation = 'device' | 'auto' | 'portrait' | 'landscape';

export interface CompanionApp {
  id: 'adguard' | 'adguardVpn';
  name: string;
  pkg: string;
  installed: boolean;
  version: string | null;
  /** PNG, base64. */
  icon: string | null;
  downloadUrl: string;
}

export interface CopyButtonStatus {
  on: boolean;
  hasShizuku: boolean;
}

export type ShizukuState = 'not_installed' | 'not_running' | 'too_old' | 'no_permission' | 'denied' | 'ready';

export interface ShizukuStatus {
  state: ShizukuState;
  /** Package name. */
  manager: string | null;
  /** PNG, base64. */
  icon: string | null;
}

export interface ConnectionResult {
  ok: boolean;
  checked: string[];
  failed: string[];
}

export type BackupResult = { cancelled: true } | { cancelled: false; items: CheckItem[]; needsFix: boolean; pinSet: boolean };

export interface CatalogApp {
  id: string;
  name: string;
  pkg: string;
  description: string;
  releasesUrl: string;
  installed: string | null;
  /** Only when asked for. */
  latest: string | null;
  latestError: string | null;
  /** PNG, base64. */
  icon: string | null;
  /** Pinohub's own, on Linux: the version that is installed and that it has not restarted into yet. */
  pending?: string | null;
  /**
   * Android: an installed Shizuku, AdGuard or AdGuard VPN. Its `latest` is set only when there is a newer version.
   */
  companion?: boolean;
}

/**
 * `display_*`: a PC's commands are in src-tauri/src/display; on Android the plugin's ask the PC over the line it
 * offered.
 */
export interface DisplayStatus {
  /** A PC: Windows, or KDE Plasma 6 on Wayland. */
  supported: boolean;
  /** A PC that cannot, with a device with USB debugging on the cable. */
  cabled?: boolean;
  /** A PC: the pen of the device can be a pen here once the user allows it (`displayPenPermit`). */
  penPermit?: boolean;
  state: 'off' | 'preparing' | 'running' | 'error';
  /** `preparing`: the step; `running`: the device; `error`: why. */
  message: string;
  /** `preparing`: 0 to 100. */
  progress: number;
  /** Android: the line to the PC is there (the PC offered it when the cable was joined). */
  linked?: boolean;
  /** The addresses, on the tailnet, of the devices on the cable (the ones whose line says who they are). */
  joined: string[];
  diagnosable?: boolean;
  /** `preparing`: the use is being made ready for the diagnosis. */
  diagnosis?: 'off' | 'preparing' | 'running' | 'done' | 'error';
  diagnosisError?: string;
}

/** Read when a use starts. */
export interface DisplayOptions {
  /** Percent of the device's screen (100, 75, 50). */
  scale: number;
  /** The Hz of the extra screen (120, 60): of the PC's monitor, the pictures a second at most, and the device's
   * screen. None until the user chooses. */
  hz?: number;
}

export interface DisplayChoices extends DisplayOptions {
  /** The device's screen shows 120 Hz, or it is not known. */
  fast: boolean;
}

export type InstallPhase = 'downloading' | 'waiting' | 'installing';

export type InstallNotice = 'restartFcitx5';

export type InstallResult =
  | { ok: true; version: string; notice?: InstallNotice }
  | { ok: false; code: string; message: string };

export type BatchInstallResult =
  | { id: string; ok: true; version: string; notice?: InstallNotice }
  | { id: string; ok: false; code: string; message: string };

export interface AppWork {
  id: string;
  name: string;
  work: string[];
  /** Confirms interrupting this work, and nothing that starts later. */
  mark: string;
}

// Mouse and keyboard sharing (development/share.md)
export type ShareSide = 'left' | 'right' | 'top' | 'bottom';
export type ShareState = 'waiting' | 'refused' | 'offline' | 'connected' | 'shizuku' | 'screen';

/** A PC: the devices at the edges of its screen. */
export interface ShareEdges {
  targets: { node: string; side: ShareSide; name: string; state: ShareState }[];
  error: string;
  /** Windows: the devices cannot be listed until the administrator rights are given again. */
  approve: boolean;
}

/** A device of the user which can be put at an edge. */
export interface ShareDevice {
  id: string;
  name: string;
  /** As Tailscale says it, in lower case. */
  os: string;
}

/** Android: who may control this device, and who asks. */
export interface ShareSources {
  approved: { cert: string; name: string }[];
  asked: { cert: string; name: string }[];
  shizuku: ShizukuState;
}

/**
 * An install: `confirmed` is the work the user agreed to interrupt (app id -> mark); `ask` is called about work that
 * starts later.
 */
export interface InstallOptions {
  confirmed: Record<string, string>;
  ask: (apps: AppWork[]) => Promise<boolean>;
  /** Android: true updates `name` although it cannot save what was typed. */
  askUnsaved: (name: string) => Promise<boolean>;
  /** Android, for Pinohub's own update: called before the new version replaces it. */
  save?: () => Promise<void>;
  /** Android, for Pinohub's own update: how the other installs ended, shown after it. */
  results?: BatchInstallResult[];
}

/** `restarting` (a PC): Pinohub is ending or restarting for its own update. */
type Restarting = { restarting?: boolean };

// Android: the hub plugin's commands (HubPlugin.kt). A PC: the app's own (app/src-tauri/src).
const call = <T>(cmd: string, args?: Record<string, unknown>) =>
  isAndroid ? invoke<T>(`plugin:hub|${cmd}`, args) : invoke<T>(cmd, args);

// Pinohub Sync: a PC has a command for each; Android has one, which answers `{ value }`.
const syncCall = <T>(cmd: string, args: Record<string, unknown> = {}) =>
  isAndroid
    ? invoke<{ value: T }>('plugin:hub|sync_call', { method: cmd, args }).then((answer) => answer.value)
    : invoke<T>(cmd, args);

function install<T>(cmd: string, args: Record<string, unknown>, options: InstallOptions): Promise<T> {
  const confirm = new Channel<{ request: number; apps: AppWork[] }>();
  confirm.onmessage = ({ request, apps }) => {
    void options.ask(apps).then((ok) => invoke('answer_update_confirm', { request, ok }));
  };
  return call<T>(cmd, { ...args, confirmed: options.confirmed, confirm });
}

export const native = {
  status: () => call<HubStatus>('status'),
  getSettings: () => call<HubSettings>('get_settings'),
  /** Android: takes in what changed in the shared copy of the settings file. */
  syncSettings: () => call<{ changed: boolean; unreadable: boolean }>('sync_settings'),
  /** Resolves whether the running service restarted with the new settings. */
  setSettings: (s: HubSettings) => call<{ restarted: boolean }>('set_settings', { ...s }),
  start: (opts?: { allowVpn?: boolean }) => call<void>('start', { allowVpn: opts?.allowVpn ?? true }),
  stop: () => call<void>('stop'),
  restart: () => call<void>('restart'),
  testInternet: () => call<{ viaProxy: string; direct: string }>('test_internet'),
  /** Android: tries the connection on every network. The whole result goes into the diagnostic log. */
  connectionTest: () => call<ConnectionResult>('connection_test'),
  /** `ok` is false when the app's Automation password is missing. */
  runAction: (action: string) => call<{ ok: boolean }>('run_action', { action }),
  companionApps: async () => (await call<{ apps: CompanionApp[] }>('companion_apps')).apps,
  openApp: async (id: CompanionApp['id']) => (await call<{ opened: boolean }>('open_app', { id })).opened,
  requestNotifications: () => call<void>('request_notifications'),
  permissions: () => call<{ needed: NamedSetting[]; missing: NamedSetting[] }>('permissions'),
  /** Android: true once after a permission notice opened the screen. */
  takePermissionRequest: async () => (await call<{ requested: boolean }>('take_permission_request')).requested,
  /** Android: notifications, the battery exception and start-on-boot at once, through Shizuku. */
  grantWithShizuku: () => call<{ notifications: boolean; battery: boolean }>('grant_with_shizuku'),
  /** The Android settings (tauri-kit's SettingChecks ids), checked in the core's process (Shizuku is there). */
  settingsCheck: (items: SettingId[]) => call<ChecksResult>('settings_check', { items }),
  /** May show Shizuku's permission dialog; checks again after granting. */
  settingsFix: (items: SettingId[]) => call<ChecksResult>('settings_fix', { items }),
  shizukuStatus: () => call<ShizukuStatus>('shizuku_status'),
  /** Resolves after the user answers Shizuku's permission dialog. */
  shizukuRequest: () => call<ShizukuStatus>('shizuku_request'),
  /** `beta`: pre-releases count as the latest too. */
  catalog: (checkLatest: boolean) => call<{ apps: CatalogApp[]; beta: boolean }>('catalog', { checkLatest }),
  setBeta: (value: boolean) => call<void>('set_beta', { value }),
  /** Android: clipboard auto-send status (sends copies to my other devices). */
  copyButton: () => call<CopyButtonStatus>('copy_button'),
  /** Turns clipboard auto-send on (grants the overlay permission through Shizuku if needed) or off. */
  setCopyButton: (value: boolean) => call<CopyButtonStatus>('set_copy_button', { value }),
  /** The message comes back as a notification. */
  serverTest: () => call<void>('server_test'),
  findServer: (port: number | null) => call<FoundServers>('find_server', { port: port ?? 0 }),
  /** The address handed over with `pinohub://setup`, given once. */
  pendingSetup: async () => (await call<{ server: string | null }>('pending_setup')).server,
  installApp: (id: string, options: InstallOptions): Promise<InstallResult & Restarting> =>
    isAndroid
      ? installOnAndroid(
          {
            install: (args) => call<InstallStep>('install_app', { id, ...args }),
            discard: () => call<void>('discard_install', { id }),
          },
          options,
        )
      : install<InstallResult & Restarting>('install_app', { id }, options),
  installApps: (ids: string[], options: InstallOptions) =>
    install<{ results: BatchInstallResult[] } & Restarting>('install_apps', { ids }, options),
  updateWork: async (ids: string[]) =>
    isAndroid ? (await call<{ apps: AppWork[] }>('update_work', { ids })).apps : call<AppWork[]>('update_work', { ids }),
  /**
   * Android, called after the screen saved: the system's installer updates Pinohub. `confirmed`: the mark of the
   * service's work the user agreed to interrupt.
   */
  prepareOwnUpdate: (confirmed?: string) => call<void>('prepare_own_update', { confirmed }),
  /** A PC: Pinohub restarts into its installed version once that interrupts nothing but what `confirmed` names. */
  restartWhenClear: (confirmed: Record<string, string>) => call<void>('restart_when_clear', { confirmed }),
  /** Given once. */
  takeInstallResults: async () =>
    isAndroid
      ? (await call<{ results: BatchInstallResult[] }>('take_install_results')).results
      : call<BatchInstallResult[]>('take_install_results'),
  /** What installs left before an older Pinohub started again for its own update, by app id; shown once (a PC). */
  takeInstallNotices: async (): Promise<Record<string, InstallNotice>> =>
    isAndroid ? {} : call<Record<string, InstallNotice>>('take_install_notices'),
  /** `done` (a PC): the apps of a batch which have ended, before the batch answers. */
  installStatus: () => call<{ states: Record<string, InstallPhase>; done?: BatchInstallResult[] }>('install_status'),
  /** AdGuard / AdGuard VPN from the official APK, through Shizuku. */
  installCompanion: (id: CompanionApp['id']) => call<InstallResult>('install_companion', { id }),
  setOnboarded: (value: boolean) => call<void>('set_onboarded', { value }),
  /** AdGuard VPN's SOCKS5, with the saved settings. */
  probeExit: () => call<CheckItem>('probe_exit'),
  openCatalogApp: async (id: string) => (await call<{ opened: boolean }>('open_catalog_app', { id })).opened,
  adguardReadBackup: () => call<BackupResult>('adguard_read_backup'),
  adguardSaveFixed: () => call<{ path: string }>('adguard_save_fixed'),
  /** Newest first; `before`: older than this clip. `login`: our own on the server. */
  clipsList: (before?: string) => call<{ clips: Clip[]; login: string }>('clips_list', { before: before ?? null }),
  clipsUsers: async () => (await call<{ users: ClipUser[] }>('clips_users')).users,
  shareEdges: () => invoke<ShareEdges>('share_status'),
  shareCandidates: () => invoke<ShareDevice[]>('share_candidates'),
  shareApprove: () => invoke<void>('share_approve'),
  shareAdd: (node: string, side: ShareSide) => invoke<void>('share_add', { node, side }),
  shareRemove: (node: string) => invoke<void>('share_remove', { node }),
  shareSources: () => invoke<ShareSources>('plugin:hub|share_status'),
  shareAnswer: (cert: string, allow: boolean) => invoke<void>('plugin:hub|share_answer', { cert, allow }),
  shareRevoke: (cert: string) => invoke<void>('plugin:hub|share_revoke', { cert }),
  /** `to`: login names; empty: only my own devices. */
  clipSendText: async (text: string, to: string[]) => (await call<{ clip: Clip }>('clip_send_text', { text, to })).clip,
  clipSendFile: (to: string[]) => call<{ cancelled: true } | { cancelled: false; clip: Clip }>('clip_send_file', { to }),
  /** Android: any clip (an image or a file as a file). A PC: a text. */
  clipCopy: (id: string) => call<void>('clip_copy', { id }),
  /** A PC: a `data:` address; null when the clip is not an image. */
  clipPreview: async (id: string) => (await invoke<{ url: string | null }>('clip_preview', { id })).url,
  // The next three are the app's Rust on every OS, so `invoke`
  clipImage: (id: string) => invoke<string>('clip_image', { id }),
  /** Reads a part at a time; null when the server cannot give one. */
  clipMedia: (id: string) => invoke<string | null>('clip_media', { id }),
  clipText: (id: string) => invoke<string>('clip_text', { id }),
  /** Saves to Download/pinohub-clip. */
  clipSave: async (id: string) => (await call<{ path: string }>('clip_save', { id })).path,
  clipDelete: (id: string) => call<void>('clip_delete', { id }),
  /** Android: the share waits until sent or discarded. */
  pendingShare: async () => (await call<{ share: Shared | null }>('pending_share')).share,
  /** My own devices get it too. */
  sendShared: async (to: string[]) => (await call<{ clips: Clip[] }>('send_shared', { to })).clips,
  discardShared: () => call<void>('discard_shared'),
  // A PC only (Android has them in `status` and `setSettings`).
  serverStatus: () => call<ServerStatus>('server_status'),
  /** Resolves the address normalized. */
  setServer: async (url: string) => (await call<{ url: string }>('set_server', { url })).url,
  tunnelStatus: () => call<TunnelStatus>('tunnel_status'),
  tunnelOptions: () => call<TunnelOptions>('tunnel_options'),
  /** Saves the options; the core starts again with them. */
  setTunnelOptions: (options: TunnelOptions) => call<void>('set_tunnel_options', { options }),
  /** Windows: sets the elevated core up (administrator rights are asked). Nothing is asked when it is not needed. */
  tunnelSetup: () => call<void>('tunnel_setup'),
  /** Stops the Tailscale app (administrator rights are asked). It can start again at the next boot. */
  tunnelStopOsTailscale: () => call<void>('tunnel_stop_os_tailscale'),
  displayStatus: () => call<DisplayStatus>('display_status'),
  /** Saves the choices. The progress is in `displayStatus`. */
  displayStart: (options?: DisplayOptions) => call<void>('display_start', { options }),
  /** Also cancels a start which is going on. */
  displayStop: () => call<void>('display_stop'),
  /** A PC: the desktop asks for the administrator's password and gives the pen its permission. */
  displayPenPermit: () => call<void>('display_pen_permit'),
  /** A PC: connects first when the screen is not in use. */
  displayDiagnose: () => call<void>('display_diagnose'),
  displayDiagnoseStop: () => call<void>('display_diagnose_stop'),
  displayOptions: () => call<DisplayChoices>('display_options'),
  /** True once after the question "extra screen?" was tapped. */
  displayDialogRequested: async () => (await call<{ requested: boolean }>('display_dialog_requested')).requested,
  /** Also true when the server was set before the first-run setup existed. */
  pcOnboarded: () => call<boolean>('pc_onboarded'),
  setPcOnboarded: (value: boolean) => call<void>('set_pc_onboarded', { value }),
  /** null when settings.jsonc can be read. */
  settingsError: () => call<string | null>('settings_error'),
  autostartEnabled: () => call<boolean>('autostart_enabled'),
  setAutostart: (value: boolean) => call<void>('set_autostart', { value }),
  setUpdateBadge: (count: number) => call<void>('set_update_badge', { count }),
  clipSendPaths: async (paths: string[], to: string[]) => (await call<{ clips: Clip[] }>('clip_send_paths', { paths, to })).clips,
  syncStatus: () => syncCall<SyncView>('sync_status'),
  syncServer: () => syncCall<ServerView>('sync_server'),
  /** "": `public/` itself. */
  syncShareEntries: (path: string) => syncCall<ShareEntry[]>('sync_share_entries', { path }),
  /** null: there is no default place. */
  syncDefaultFolder: (name: string) => syncCall<Place | null>('sync_default_folder', { name }),
  /** null when cancelled. */
  syncPickFolder: () =>
    isAndroid
      ? invoke<{ value: Place | null }>('plugin:hub|sync_pick_folder').then((answer) => answer.value)
      : invoke<Place | null>('sync_pick_folder'),
  /** Android: 「モバイル通信でも同期」. */
  syncMobile: () => syncCall<boolean>('sync_mobile'),
  setSyncMobile: (on: boolean) => syncCall<void>('sync_set_mobile', { on }),
  /**
   * Changes nothing. `all`: the list of what no device synchronises (null: as the folder has it); `here`: what this
   * device leaves out besides.
   */
  syncCheck: (root: string, path: string, all: string[] | null, here: string[]) =>
    syncCall<SyncCheck>('sync_check', { root, path, all, here }),
  /**
   * `ifEmpty`: the share was not compared with this folder, which holds files; `choice`: whose content is taken where
   * the two sides differ. False: the share's folder turns out to hold files, and nothing was added.
   */
  syncAdd: (
    root: string,
    path: string,
    ifEmpty: boolean,
    choice: JoinChoice | null,
    all: string[] | null,
    here: string[],
  ) => syncCall<boolean>('sync_add', { root, path, ifEmpty, choice, all, here }),
  syncCancelAdd: () => syncCall<void>('sync_cancel_add'),
  syncAppSettingsCheck: () => syncCall<AppSettingsCheck>('sync_app_settings_check'),
  /** `choice`: null where the server has no settings; false: it has some by now, and nothing was started. */
  syncAppSettingsStart: (choice: JoinChoice | null) => syncCall<boolean>('sync_app_settings_start', { choice }),
  /** `id` null: of a new folder. `chosen`: what was chosen for a folder being added. */
  syncExcludes: (id: string | null, chosen: Chosen | null) => syncCall<ExcludeLists>('sync_excludes', { id, chosen }),
  /** Splits the list of a folder being added into its two parts; `base`: as it was read. An error for a bad line. */
  syncParted: (list: string[], base: string[]) => syncCall<Chosen>('sync_parted', { list, base }),
  syncExcluded: (id: string) => syncCall<Excluded>('sync_excluded', { id }),
  /** `base`: the list as it was shown. */
  syncSetExcludes: (id: string, list: string[], base: string[]) => syncCall<void>('sync_set_excludes', { id, list, base }),
  /** `list` with a file or folder turned round (`excluded` now) under `condition` ("": all devices). */
  syncTurn: (list: string[], condition: string, path: string, dir: boolean, excluded: boolean) =>
    syncCall<string[]>('sync_turn', { list, condition, path, dir, excluded }),
  syncCheckList: (list: string[]) => syncCall<string[]>('sync_check_list', { list }),
  /** `open`: listed besides the top. `root`: of a folder being added. */
  syncTree: (of: {
    id: string | null;
    root: string | null;
    list: string[];
    selection: string;
    open: string[];
    fresh: boolean;
  }) => syncCall<ExcludeTree>('sync_tree', of),
  syncOpen: (id: string) => (isAndroid ? invoke<void>('plugin:hub|sync_open', { id }) : invoke<void>('sync_open', { id })),
  /** null: every folder. */
  syncNow: (id: string | null) => syncCall<void>('sync_now', { id }),
  syncSetPaused: (id: string, paused: boolean) => syncCall<void>('sync_set_paused', { id, paused }),
  /** The folder's setting, the same for every device. */
  syncSetPolicy: (id: string, policy: ConflictPolicy) => syncCall<void>('sync_set_policy', { id, policy }),
  syncApprove: (id: string, token: string) => syncCall<void>('sync_approve', { id, token }),
  /** False: not complete yet, and is finished later. */
  syncRevert: (id: string, token: string) => syncCall<boolean>('sync_revert', { id, token }),
  /** The files stay. */
  syncRemove: (id: string) => syncCall<void>('sync_remove', { id }),
  /** For every device; the files stay everywhere. */
  syncRemoveAll: (id: string) => syncCall<void>('sync_remove_all', { id }),
  /** `preview`: only counts. */
  syncRevertChange: (id: string, change: string, mode: RevertMode, path: string | null, preview: boolean) =>
    syncCall<RevertResult>('sync_revert_change', { id, change, mode, path, preview }),
  syncProblems: (id: string) => syncCall<SyncProblem[]>('sync_problems', { id }),
  syncConflicts: (id: string) => syncCall<ConflictSummary[]>('sync_conflicts', { id }),
  syncConflict: (id: string, conflict: string) => syncCall<ConflictDetail>('sync_conflict', { id, conflict }),
  syncResolve: (id: string, conflict: string, choice: ConflictChoice, currentVersion: string | null) =>
    syncCall<void>('sync_resolve', { id, conflict, choice, currentVersion }),
  syncFiles: (id: string) => syncCall<ListedFile[]>('sync_files', { id }),
  syncChanges: (id: string, before: string | null) => syncCall<HistoryPage>('sync_changes', { id, before }),
  syncChange: (id: string, change: string, after: string | null) =>
    syncCall<EntryFiles>('sync_change', { id, change, after }),
  syncCompare: (id: string, path: string, before: FileContent | null, after: FileContent | null) =>
    syncCall<Compare>('sync_compare', { id, path, before, after }),
  /** `before`: the `next` of the page of the newer ones. */
  syncVersions: (id: string, path: string, before: string | null) =>
    syncCall<SyncVersions>('sync_versions', { id, path, before }),
  syncAffected: (id: string, token: string) => syncCall<AffectedFile[]>('sync_affected', { id, token }),
  syncRestore: (id: string, path: string, version: string, currentVersion: string | null) =>
    syncCall<void>('sync_restore', { id, path, version, currentVersion }),
};

export const ANDROID_SETTINGS: { id: SettingId; name: string }[] = [
  { id: 'notifications', name: '通知' },
  { id: 'battery', name: '電池の最適化から除外' },
];

/** Not needed by the first-run setup. Android 11 and later: the settings file in the shared storage. */
export const SETTINGS_FILE_ACCESS: { id: SettingId; name: string } = { id: 'all_files', name: 'すべてのファイルへのアクセス' };

/** Through the hub's core: the screen's process has no Shizuku binder. */
export const hubSettings: SettingsBackend = {
  check: (items) => native.settingsCheck(items),
  fix: (items) => native.settingsFix(items),
  openShizuku: async () => (await native.runAction('shizuku_open')).ok,
};
