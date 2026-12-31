// The Android hub plugin (app/src-tauri/plugins/hub): every command goes straight to Kotlin (HubPlugin.kt).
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
  /** A button the plugin can run (runAction); empty when there is none. */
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
  /** Set when the status could not be read. */
  error: string;
}

export interface HubStatus {
  state: ServiceState;
  lastError: string;
  coreVersion: string;
  version: string;
  /** Android's API level. */
  sdk?: number;
  proxyPort: number;
  notifications: boolean;
  batteryUnrestricted: boolean;
  /** The device name for the tailnet (empty: pinohub-<model>). */
  hostname: string;
  /** The first-run setup was finished (or the device was set up before it existed). */
  onboarded: boolean;
  /** Only while the service runs. */
  tailscale: TailscaleStatus | null;
  checks: CheckItem[];
  /** Just started and not everything is fine yet: show "starting", not the problems. */
  settling: boolean;
  /** The companion apps the core uses (or would use): without AdGuard, pinohub is the VPN. */
  routing: Routing;
  /** True when the running core currently holds Android's VPN interface. */
  vpnActive: boolean;
  /** The connection to 3pino Works Server (messages and clips). */
  server: ServerStatus;
}

/** A PC: the tailnet core that pinohub runs (the Rust side, `tunnel/`). */
export interface TunnelStatus {
  enabled: boolean;
  /** `off`, `missing` (no core in this build), `starting`, `login`, `approval`, `running`, `error`. */
  state: 'off' | 'missing' | 'starting' | 'login' | 'approval' | 'running' | 'error' | 'conflict';
  /** The node's name on the tailnet. */
  hostname: string;
  network: string;
  /** Where to sign in (state `login`). */
  authUrl: string;
  /** Why the core stopped (state `error`). */
  error: string;
  /**
   * The tun device (every program reaches the tailnet): `off` (no core to make it), `on`, `setup` (Windows:
   * administrator rights are needed), `outdated` (Windows: the core set up before runs, the rights are needed to
   * update it), `unavailable` (see `tunNote`). Empty until it is decided.
   */
  tun: '' | 'off' | 'on' | 'setup' | 'outdated' | 'unavailable';
  tunNote: string;
  /** This device's address on the tailnet and the other devices (state `running`). */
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

/** A 3pino Works Server found on the tailnet. */
export interface FoundServer {
  /** The device's name. */
  name: string;
  url: string;
  /** `ready`: can be used. `old`: older than v0.2.0 (no pinohub's part). `down`: reports a problem. */
  kind: 'ready' | 'old' | 'down';
  /** The server's version (empty if it did not say). */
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
  /** The user's login name on the server, once connected. */
  login: string;
  /** Why the last try failed. */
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
  /** The way up the extra screen is held in (read when it opens). */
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
  /** The launcher icon (PNG, base64) when installed. */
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
  /** The installed Shizuku app (package), if any. */
  manager: string | null;
  /** The Shizuku app's launcher icon (PNG, base64), if installed. */
  icon: string | null;
}

/** What the connection test says on the screen: what it checked, and what of that failed (none when `ok`). */
export interface ConnectionResult {
  ok: boolean;
  checked: string[];
  failed: string[];
}

/** The check of AdGuard's settings export. */
export type BackupResult = { cancelled: true } | { cancelled: false; items: CheckItem[]; needsFix: boolean; pinSet: boolean };

export interface CatalogApp {
  id: string;
  name: string;
  pkg: string;
  description: string;
  releasesUrl: string;
  /** Installed version, or null. */
  installed: string | null;
  /** Latest release (only when asked for), or null. */
  latest: string | null;
  latestError: string | null;
  /** The launcher icon (PNG, base64) when installed. */
  icon: string | null;
  /** Pinohub's own, on Linux: the version that is installed and that it has not restarted into yet. */
  pending?: string | null;
  /**
   * Android: an installed Shizuku, AdGuard or AdGuard VPN, updated in its row under 依存関係. Its `latest` is set only
   * when there is a newer version.
   */
  companion?: boolean;
}

/**
 * A device on USB as a PC's extra screen (`display_*`: a PC's own commands in src-tauri/src/display; on Android the
 * plugin's, which ask the PC over the line it offered). The same words on both.
 */
export interface DisplayStatus {
  /** This device can do it (a PC: Windows, or KDE Plasma 6 on Wayland). */
  supported: boolean;
  /** A PC that cannot, with a device with USB debugging on the cable. */
  cabled?: boolean;
  /** A PC: the pen of the device can be a pen here once the user allows it (`displayPenPermit`). */
  penPermit?: boolean;
  state: 'off' | 'preparing' | 'running' | 'error';
  /** `preparing`: the step; `running`: the device; `error`: why. */
  message: string;
  /** `preparing`: how far it has come, 0 to 100. */
  progress: number;
  /** Android: the line to the PC is there (the PC offered it when the cable was joined). */
  linked?: boolean;
  /** The addresses, on the tailnet, of the devices on the cable (the ones whose line says who they are). */
  joined: string[];
  /** A PC: the delay can be diagnosed here. */
  diagnosable?: boolean;
  /** A PC: the diagnosis of the delay (「拡張画面の診断」). `preparing`: the use is being made ready for it. */
  diagnosis?: 'off' | 'preparing' | 'running' | 'done' | 'error';
  /** `diagnosis` is `error`: why. */
  diagnosisError?: string;
}

/** What the user chose for the extra screen's picture (`display_options`); read when a use starts. */
export interface DisplayOptions {
  /** The size of the picture: the percent of the device's screen (100, 75, 50). */
  scale: number;
  /** The Hz of the extra screen (120, 60): of the PC's monitor, the pictures a second at most, and the device's
   * screen. None until the user chooses. */
  hz?: number;
}

/** What the dialog shows (`display_options`). */
export interface DisplayChoices extends DisplayOptions {
  /** The device's screen shows 120 Hz, or it is not known. */
  fast: boolean;
}

export type InstallPhase = 'downloading' | 'waiting' | 'installing';

/** What the app's step after an install left to the user (a PC: src-tauri/src/apps/after_install.rs). */
export type InstallNotice = 'restartFcitx5';

export type InstallResult =
  | { ok: true; version: string; notice?: InstallNotice }
  | { ok: false; code: string; message: string };

export type BatchInstallResult =
  | { id: string; ok: true; version: string; notice?: InstallNotice }
  | { id: string; ok: false; code: string; message: string };

/** The work in progress of an app, which updating it would interrupt. */
export interface AppWork {
  id: string;
  name: string;
  work: string[];
  /** Confirms interrupting this work, and nothing that starts later. */
  mark: string;
}

/**
 * An install: `confirmed` is the work the user agreed to interrupt (app id -> mark); `ask` is called about work that
 * starts later.
 */
export interface InstallOptions {
  confirmed: Record<string, string>;
  ask: (apps: AppWork[]) => Promise<boolean>;
  /** Android: the app `name` cannot save what was typed; whether to update it all the same. */
  askUnsaved: (name: string) => Promise<boolean>;
  /** Android, Pinohub's own: saves what the screen shows before the new version replaces it. */
  save?: () => Promise<void>;
  /** Android, Pinohub's own: how the other installs ended, shown after it. */
  results?: BatchInstallResult[];
}

/** `restarting` (a PC): Pinohub is ending or restarting for its own update. */
type Restarting = { restarting?: boolean };

// Android: the Kotlin plugin. A PC: the app's own commands (src-tauri/src), which have the 3pino Works apps' install
// and update (`catalog`, `set_beta`, `install_app`, `open_catalog_app`), the server (`server_test`) and the clips
// (`clips_list`, `clip_send_text`, ...), plus the PC's own below (`serverStatus`, `setServer`, ...).
const call = <T>(cmd: string, args?: Record<string, unknown>) =>
  isAndroid ? invoke<T>(`plugin:hub|${cmd}`, args) : invoke<T>(cmd, args);

// Pinohub Sync: a PC has a command for each; on Android they go to the core's process through one, which answers
// `{ value }`.
const syncCall = <T>(cmd: string, args: Record<string, unknown> = {}) =>
  isAndroid
    ? invoke<{ value: T }>('plugin:hub|sync_call', { method: cmd, args }).then((answer) => answer.value)
    : invoke<T>(cmd, args);

/** An install command with what a PC's one needs on top of `args`. */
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
  /** Android: the permissions the features in use need (`needed`), and those not in place (`missing`). */
  permissions: () => call<{ needed: NamedSetting[]; missing: NamedSetting[] }>('permissions'),
  /** Android: whether a permission notice opened the screen (true once). */
  takePermissionRequest: async () => (await call<{ requested: boolean }>('take_permission_request')).requested,
  /** Android: notifications, the battery exception and start-on-boot at once, through Shizuku. */
  grantWithShizuku: () => call<{ notifications: boolean; battery: boolean }>('grant_with_shizuku'),
  /** The Android settings (tauri-kit's SettingChecks ids), checked in the core's process (Shizuku is there). */
  settingsCheck: (items: SettingId[]) => call<ChecksResult>('settings_check', { items }),
  /** Grants what is missing through Shizuku (its permission dialog first, when needed), then checks again. */
  settingsFix: (items: SettingId[]) => call<ChecksResult>('settings_fix', { items }),
  shizukuStatus: () => call<ShizukuStatus>('shizuku_status'),
  /** Shows Shizuku's permission dialog; resolves with the state after the answer. */
  shizukuRequest: () => call<ShizukuStatus>('shizuku_request'),
  /** The 3pino Works apps; `beta`: pre-releases count as the latest too. */
  catalog: (checkLatest: boolean) => call<{ apps: CatalogApp[]; beta: boolean }>('catalog', { checkLatest }),
  setBeta: (value: boolean) => call<void>('set_beta', { value }),
  /** Android: clipboard auto-send status (sends copies to my other devices). */
  copyButton: () => call<CopyButtonStatus>('copy_button'),
  /** Turns clipboard auto-send on (grants the overlay permission through Shizuku if needed) or off. */
  setCopyButton: (value: boolean) => call<CopyButtonStatus>('set_copy_button', { value }),
  /** Asks the server for a test message; it comes back as a notification. */
  serverTest: () => call<void>('server_test'),
  /** Looks for 3pino Works Servers among the online devices of the tailnet (only when asked). */
  findServer: (port: number | null) => call<FoundServers>('find_server', { port: port ?? 0 }),
  /** The address an app handed over with `pinohub://setup` (once); null if none. */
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
  /** Desktop: downloads and verifies all targets in parallel, installing Linux debs in one `pkexec dpkg -i` call. */
  installApps: (ids: string[], options: InstallOptions) =>
    install<{ results: BatchInstallResult[] } & Restarting>('install_apps', { ids }, options),
  /** The work that updating the apps would interrupt; empty: nothing to ask about. */
  updateWork: async (ids: string[]) =>
    isAndroid ? (await call<{ apps: AppWork[] }>('update_work', { ids })).apps : call<AppWork[]>('update_work', { ids }),
  /**
   * Android: Pinohub's screen has saved, and the system's installer updates it (the settings screen). `confirmed` is
   * the mark of the service's work the user agreed to interrupt.
   */
  prepareOwnUpdate: (confirmed?: string) => call<void>('prepare_own_update', { confirmed }),
  /** A PC: Pinohub restarts into its installed version once that interrupts nothing but what `confirmed` names. */
  restartWhenClear: (confirmed: Record<string, string>) => call<void>('restart_when_clear', { confirmed }),
  /** How installs ended whose screen could not be told (Pinohub restarted, a PC's window was closed); shown once. */
  takeInstallResults: async () =>
    isAndroid
      ? (await call<{ results: BatchInstallResult[] }>('take_install_results')).results
      : call<BatchInstallResult[]>('take_install_results'),
  /** What installs left before an older Pinohub started again for its own update, by app id; shown once (a PC). */
  takeInstallNotices: async (): Promise<Record<string, InstallNotice>> =>
    isAndroid ? {} : call<Record<string, InstallNotice>>('take_install_notices'),
  /**
   * Active catalog installs and their phase (`downloading`, `waiting`, `installing`). `done` (a PC): how the apps of a
   * batch that have ended already went, as the batch will answer at its end.
   */
  installStatus: () => call<{ states: Record<string, InstallPhase>; done?: BatchInstallResult[] }>('install_status'),
  /** AdGuard / AdGuard VPN from the official APK, through Shizuku. */
  installCompanion: (id: CompanionApp['id']) => call<InstallResult>('install_companion', { id }),
  setOnboarded: (value: boolean) => call<void>('set_onboarded', { value }),
  /** AdGuard VPN's SOCKS5 with the saved settings, checked now. */
  probeExit: () => call<CheckItem>('probe_exit'),
  openCatalogApp: async (id: string) => (await call<{ opened: boolean }>('open_catalog_app', { id })).opened,
  /** Lets the user pick AdGuard's settings export and checks it. */
  adguardReadBackup: () => call<BackupResult>('adguard_read_backup'),
  /** Writes the fixed copy of the picked export; resolves where. */
  adguardSaveFixed: () => call<{ path: string }>('adguard_save_fixed'),
  // Clips (Android and a PC): the shared clipboard and files of the server's users.
  /** The history, newest first; `before`: older than this clip. `login`: who we are on the server. */
  clipsList: (before?: string) => call<{ clips: Clip[]; login: string }>('clips_list', { before: before ?? null }),
  clipsUsers: async () => (await call<{ users: ClipUser[] }>('clips_users')).users,
  /** `to`: login names; empty: only my own devices. */
  clipSendText: async (text: string, to: string[]) => (await call<{ clip: Clip }>('clip_send_text', { text, to })).clip,
  /** Lets the user pick a file and sends it. */
  clipSendFile: (to: string[]) => call<{ cancelled: true } | { cancelled: false; clip: Clip }>('clip_send_file', { to }),
  /** Android: any clip (an image or a file as a file). A PC: a text. */
  clipCopy: (id: string) => call<void>('clip_copy', { id }),
  /** A PC: an image clip as a `data:` address, for copying it as an image; null when it is not an image. */
  clipPreview: async (id: string) => (await invoke<{ url: string | null }>('clip_preview', { id })).url,
  /** An address on this device which reads an image clip, for its `<img>`. The app's Rust on every OS. */
  clipImage: (id: string) => invoke<string>('clip_image', { id }),
  /** An address on this device which reads a clip's content a part at a time (a video's and a PDF's preview); null
      when the server cannot give a part of it. The app's Rust on every OS. */
  clipMedia: (id: string) => invoke<string | null>('clip_media', { id }),
  /** The text of a text clip the history came without (a large one). The app's Rust on every OS. */
  clipText: (id: string) => invoke<string>('clip_text', { id }),
  /** Saves to Download/pinohub-clip; resolves where. */
  clipSave: async (id: string) => (await call<{ path: string }>('clip_save', { id })).path,
  clipDelete: (id: string) => call<void>('clip_delete', { id }),
  /** Android: what another app shared to pinohub (it waits until sent or discarded); null if none. */
  pendingShare: async () => (await call<{ share: Shared | null }>('pending_share')).share,
  /** Sends what was shared to `to` (and my own devices). */
  sendShared: async (to: string[]) => (await call<{ clips: Clip[] }>('send_shared', { to })).clips,
  discardShared: () => call<void>('discard_shared'),
  // A PC only (Android has them in `status` and `setSettings`).
  /** The connection to 3pino Works Server. */
  serverStatus: () => call<ServerStatus>('server_status'),
  /** Saves the address (as typed) and connects; resolves it normalized. */
  setServer: async (url: string) => (await call<{ url: string }>('set_server', { url })).url,
  /** The tailnet core on this PC. */
  tunnelStatus: () => call<TunnelStatus>('tunnel_status'),
  tunnelOptions: () => call<TunnelOptions>('tunnel_options'),
  /** Saves the options; the core starts again with them. */
  setTunnelOptions: (options: TunnelOptions) => call<void>('set_tunnel_options', { options }),
  /** Windows: sets the elevated core up (administrator rights are asked). Nothing is asked when it is not needed. */
  tunnelSetup: () => call<void>('tunnel_setup'),
  /** Stops the Tailscale app (administrator rights are asked). It can start again at the next boot. */
  tunnelStopOsTailscale: () => call<void>('tunnel_stop_os_tailscale'),
  displayStatus: () => call<DisplayStatus>('display_status'),
  /** Starts the device as the extra screen with the choices (saved); the progress is in `displayStatus`. */
  displayStart: (options?: DisplayOptions) => call<void>('display_start', { options }),
  /** Ends the use, or cancels the start that is going. */
  displayStop: () => call<void>('display_stop'),
  /** A PC: the desktop asks for the administrator's password and gives the pen its permission. */
  displayPenPermit: () => call<void>('display_pen_permit'),
  /** A PC: diagnoses the extra screen's delay, connecting first when it is not in use. */
  displayDiagnose: () => call<void>('display_diagnose'),
  displayDiagnoseStop: () => call<void>('display_diagnose_stop'),
  displayOptions: () => call<DisplayChoices>('display_options'),
  /** Whether the question "extra screen?" was answered with a tap since the last time (once). */
  displayDialogRequested: async () => (await call<{ requested: boolean }>('display_dialog_requested')).requested,
  /** Whether the first-run setup is over (finished, or the server was set before it existed). */
  pcOnboarded: () => call<boolean>('pc_onboarded'),
  setPcOnboarded: (value: boolean) => call<void>('set_pc_onboarded', { value }),
  /** What is wrong with settings.jsonc; null when it can be read. */
  settingsError: () => call<string | null>('settings_error'),
  /** Whether Pinohub starts in the tray when the user logs in. */
  autostartEnabled: () => call<boolean>('autostart_enabled'),
  setAutostart: (value: boolean) => call<void>('set_autostart', { value }),
  /** How many 3pino Works apps have an update: a mark on the taskbar button and the tray icon (0: none). */
  setUpdateBadge: (count: number) => call<void>('set_update_badge', { count }),
  /** Sends files dropped on the window. */
  clipSendPaths: async (paths: string[], to: string[]) => (await call<{ clips: Clip[] }>('clip_send_paths', { paths, to })).clips,
  // Pinohub Sync: folders kept the same as folders of the share (src-tauri/src/sync).
  syncStatus: () => syncCall<SyncView>('sync_status'),
  /** Whether the server can synchronise, and every sync folder it has (asks it). */
  syncServer: () => syncCall<ServerView>('sync_server'),
  /** What a folder of the share holds ("": `public/` itself). */
  syncShareEntries: (path: string) => syncCall<ShareEntry[]>('sync_share_entries', { path }),
  /** Where a download goes unless another folder is picked; null: there is no such place. */
  syncDefaultFolder: (name: string) => syncCall<Place | null>('sync_default_folder', { name }),
  /** The folder picker; null when cancelled. */
  syncPickFolder: () =>
    isAndroid
      ? invoke<{ value: Place | null }>('plugin:hub|sync_pick_folder').then((answer) => answer.value)
      : invoke<Place | null>('sync_pick_folder'),
  /** Android: 「モバイル通信でも同期」. */
  syncMobile: () => syncCall<boolean>('sync_mobile'),
  setSyncMobile: (on: boolean) => syncCall<void>('sync_set_mobile', { on }),
  /**
   * What adding `root` as `path` of the share would do; changes nothing. `all`: the list of what no device
   * synchronises (null: as the folder has it); `here`: what this device leaves out besides.
   */
  syncCheck: (root: string, path: string, all: string[] | null, here: string[]) =>
    syncCall<SyncCheck>('sync_check', { root, path, all, here }),
  /** false: the folder of the share has files which the counts did not show; nothing was added. */
  /** `ifEmpty`: the share was not compared with a folder which holds files: false when it holds files too. */
  /** `choice`: whose content is taken where the two sides differ. */
  syncAdd: (
    root: string,
    path: string,
    ifEmpty: boolean,
    choice: JoinChoice | null,
    all: string[] | null,
    here: string[],
  ) => syncCall<boolean>('sync_add', { root, path, ifEmpty, choice, all, here }),
  syncCancelAdd: () => syncCall<void>('sync_cancel_add'),
  /** What 「開始」 of 「アプリの設定」 would do. */
  syncAppSettingsCheck: () => syncCall<AppSettingsCheck>('sync_app_settings_check'),
  /** `choice`: null where the server has no settings; false: it has some by now, and nothing was started. */
  syncAppSettingsStart: (choice: JoinChoice | null) => syncCall<boolean>('sync_app_settings_start', { choice }),
  /**
   * What a folder does not synchronise; `id` null: of a folder which is new. `chosen`: of one being added, what was
   * chosen for it.
   */
  syncExcludes: (id: string | null, chosen: Chosen | null) => syncCall<ExcludeLists>('sync_excludes', { id, chosen }),
  /** The list of a folder being added back in its two parts; `base`: as it was read. An error for a bad line. */
  syncParted: (list: string[], base: string[]) => syncCall<Chosen>('sync_parted', { list, base }),
  /** What a folder of this device does not synchronise. */
  syncExcluded: (id: string) => syncCall<Excluded>('sync_excluded', { id }),
  /** `base`: the list as it was shown. */
  syncSetExcludes: (id: string, list: string[], base: string[]) => syncCall<void>('sync_set_excludes', { id, list, base }),
  /** `list` with a file or folder turned round (`excluded` now) under `condition` ("": all devices). */
  syncTurn: (list: string[], condition: string, path: string, dir: boolean, excluded: boolean) =>
    syncCall<string[]>('sync_turn', { list, condition, path, dir, excluded }),
  /** The mistakes of a list, by line. */
  syncCheckList: (list: string[]) => syncCall<string[]>('sync_check_list', { list }),
  /** The files of a folder, for the folders `open` besides the top; `root`: the one of a folder being added. */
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
  /** 「反映」 the large change named by `token`. */
  syncApprove: (id: string, token: string) => syncCall<void>('sync_approve', { id, token }),
  /** 「元に戻す」. */
  /** False: it is not complete yet, and is finished later. */
  syncRevert: (id: string, token: string) => syncCall<boolean>('sync_revert', { id, token }),
  /** Stops synchronising the folder; the files stay. */
  syncRemove: (id: string) => syncCall<void>('sync_remove', { id }),
  /** Unregisters the folder for every device; the files stay everywhere. */
  syncRemoveAll: (id: string) => syncCall<void>('sync_remove_all', { id }),
  /** Puts back what an entry of the history changed; `preview`: only counts it. */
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

/** The Android settings the setup needs (on the setup's Android step and in the settings). */
export const ANDROID_SETTINGS: { id: SettingId; name: string }[] = [
  { id: 'notifications', name: '通知' },
  { id: 'battery', name: '電池の最適化から除外' },
];

/** In the settings only (not needed by the setup): the settings file in the shared storage, Android 11 and later. */
export const SETTINGS_FILE_ACCESS: { id: SettingId; name: string } = { id: 'all_files', name: 'すべてのファイルへのアクセス' };

/** app-kit-web's SettingChecks through the hub's core (the screen's process has no Shizuku binder). */
export const hubSettings: SettingsBackend = {
  check: (items) => native.settingsCheck(items),
  fix: (items) => native.settingsFix(items),
  openShizuku: async () => (await native.runAction('shizuku_open')).ok,
};
