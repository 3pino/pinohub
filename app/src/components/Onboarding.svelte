<script lang="ts">
  import { onMount } from 'svelte';
  import BatteryCharging from '@lucide/svelte/icons/battery-charging';
  import Bell from '@lucide/svelte/icons/bell';
  import CircleAlert from '@lucide/svelte/icons/circle-alert';
  import CircleCheck from '@lucide/svelte/icons/circle-check';
  import CircleX from '@lucide/svelte/icons/circle-x';
  import Download from '@lucide/svelte/icons/download';
  import ExternalLink from '@lucide/svelte/icons/external-link';
  import LogIn from '@lucide/svelte/icons/log-in';
  import Power from '@lucide/svelte/icons/power';
  import ShieldCheck from '@lucide/svelte/icons/shield-check';
  import X from '@lucide/svelte/icons/x';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import IconButton from '@3pino/ui-kit-web/IconButton.svelte';
  import Section from '@3pino/ui-kit-web/Section.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import StatusLine from '@3pino/ui-kit-web/StatusLine.svelte';
  import Toggle from '@3pino/ui-kit-web/Toggle.svelte';
  import { installErrorText, SHIZUKU_SOURCES, SHIZUKU_TEXT } from '../lib/apps';
  import { ADGUARD_ARRIVES, adguardWorking, parsePort, tailnetLabel } from '../lib/checks';
  import { errorText } from '../lib/errors';
  import { hub } from '../lib/hub.svelte';
  import { native, type CheckItem, type CompanionApp, type ShizukuStatus } from '../lib/native';
  import { openExternal } from '../lib/open';
  import { settings } from '../lib/settings.svelte';
  import { showError } from '../lib/showError';
  import { ui, type OnboardingStep } from '../lib/ui.svelte';
  import AppIcon from './AppIcon.svelte';
  import LoginDialog from './LoginDialog.svelte';
  import OpenAppButton from './OpenAppButton.svelte';
  import ServerPicker from './ServerPicker.svelte';
  import ServiceStatus from './ServiceStatus.svelte';

  // The first-run setup, one step per screen. Steps whose result can be read move on by
  // themselves once done; the others are confirmed by the user. AdGuard VPN and AdGuard can be skipped.
  let {
    mode,
    startAt = null,
    onclose,
  }: { mode: 'first' | 'again'; startAt?: OnboardingStep | null; onclose: () => void } = $props();

  type StepId = OnboardingStep;
  const STEPS: { id: StepId; title: string; skippable?: boolean; auto?: boolean }[] = [
    { id: 'welcome', title: 'pinohub' },
    // Shizuku first: with it, the Android settings are granted in one go (no system screens)
    { id: 'shizuku', title: 'Shizuku', auto: true },
    { id: 'android', title: 'Android の設定', auto: true },
    { id: 'adguardVpn', title: 'AdGuard VPN', skippable: true, auto: true },
    { id: 'adguard', title: 'AdGuard', skippable: true },
    { id: 'login', title: 'tailnet にログイン', auto: true },
    { id: 'server', title: 'サーバー', auto: true },
    { id: 'start', title: '起動' },
  ];

  // Opened at one step (from the apps screen): back from there closes.
  const firstStep = Math.max(0, STEPS.findIndex((s) => s.id === startAt));
  let step = $state(firstStep);
  const current = $derived(STEPS[step]);
  const status = $derived(hub.status);

  // ---- what each step reads ----
  let shizuku = $state<ShizukuStatus | null>(null);
  let exit = $state<CheckItem | null>(null);
  let installing = $state<CompanionApp['id'] | null>(null);
  let busy = $state(false);

  const vpnApp = $derived(hub.apps.find((a) => a.id === 'adguardVpn'));
  const adguardApp = $derived(hub.apps.find((a) => a.id === 'adguard'));
  const shizukuReady = $derived(shizuku?.state === 'ready');

  // AdGuard VPN's SOCKS5 (edited here, saved to the settings).
  let exitPort = $state('1080');
  let exitUser = $state('');
  let exitPassword = $state('');

  // AdGuard's settings export: checked, fixed, imported back.
  let backup = $state<{ items: CheckItem[]; needsFix: boolean } | null>(null);
  let savedPath = $state<string | null>(null);
  let imported = $state(false);

  let loginUrl = $state<string | null>(null);
  let loggedIn = $state(false);
  let moving = $state(false);

  $effect(() => {
    if (status?.state === 'running' && status.tailscale?.state === 'Running') {
      loggedIn = true;
    }
  });

  function isDone(id: StepId): boolean {
    switch (id) {
      case 'welcome':
        return true;
      case 'android':
        return !!status?.notifications && !!status?.batteryUnrestricted && !!settings.value?.startOnBoot;
      case 'shizuku':
        return shizukuReady;
      case 'adguardVpn':
        return !!vpnApp?.installed && exit?.level === 'ok';
      case 'adguard':
        return !!adguardApp?.installed && ((!!backup && (!backup.needsFix || imported)) || adguardWorking(status));
      case 'login':
        return loggedIn || (status?.state === 'running' && status.tailscale?.state === 'Running');
      case 'server':
        // Not the address alone: the connection must work
        return status?.state === 'running' && status.server.state === 'connected';
      case 'start':
        return status?.state === 'running' && (status.routing.adguard || status.vpnActive);
    }
  }

  const done = $derived(isDone(current.id));
  const last = $derived(step === STEPS.length - 1);

  async function go(to: number) {
    if (moving) return;
    const next = Math.max(0, Math.min(STEPS.length - 1, to));
    const s = hub.status;
    // Login without AdGuard runs proxy-only so Android does not prompt for VPN before sign-in.
    // Stop that temporary run before the start step so the user turns on the VPN there.
    if (STEPS[next].id === 'start' && s?.state === 'running' && !s.routing.adguard && !s.vpnActive) {
      moving = true;
      busy = true;
      try {
        await native.stop();
        hub.status = await native.status();
      } catch {
        // ServiceStatus lets the user start with VPN either way.
      } finally {
        busy = false;
        moving = false;
      }
    }
    step = next;
  }

  async function finish() {
    try {
      await native.setOnboarded(true);
    } catch (e) {
      showError(e);
    }
    if (hub.status) hub.status = { ...hub.status, onboarded: true };
    ui.selectTab('home');
    onclose();
  }

  /** Whether the step's state has been read since it was shown (before that, "not done" means "unknown"). */
  function isLoaded(id: StepId): boolean {
    switch (id) {
      case 'android':
        return !!status && !!settings.value;
      case 'shizuku':
        return !!shizuku;
      case 'adguardVpn':
        return hub.apps.length > 0 && (!vpnApp?.installed || exit !== null);
      case 'login':
      case 'server':
        return !!status;
      default:
        return true;
    }
  }
  const loaded = $derived(isLoaded(current.id));

  // A step that becomes done while it is shown moves on by itself. One that was done already when
  // its state was first read does not (set up before, or going back): the user presses 次へ.
  let seenStep = -1;
  let wasDone: boolean | null = null;
  $effect(() => {
    const d = done;
    const s = step;
    const l = loaded;
    if (s !== seenStep) {
      seenStep = s;
      wasDone = null;
    }
    if (!l) return;
    if (wasDone === null) {
      wasDone = d;
      return;
    }
    if (d && !wasDone && current.auto) {
      setTimeout(() => {
        if (step === s) void go(s + 1);
      }, 700);
    }
    wasDone = d;
  });

  // Back: the previous step (from the first one, close when it was opened again).
  $effect(() => {
    if (step > firstStep) {
      const s = step;
      return ui.pushLayer(() => void go(s - 1));
    }
    if (mode === 'again') return ui.pushLayer(onclose);
  });

  // ---- reading the state ----
  async function loadShizuku() {
    try {
      shizuku = await native.shizukuStatus();
    } catch {
      // Shown as unknown; read again soon.
    }
  }

  async function probeExit() {
    if (!vpnApp?.installed) return;
    try {
      exit = await native.probeExit();
    } catch {
      exit = null;
    }
  }

  onMount(() => {
    void hub.refresh();
    void loadShizuku();
    void (async () => {
      if (!settings.value) await settings.load();
      const s = settings.value;
      if (s) {
        exitPort = String(s.exitPort);
        exitUser = s.exitUser;
        exitPassword = s.exitPassword;
      }
    })();
    // Shizuku and AdGuard VPN change outside pinohub: read them again now and then.
    const timer = setInterval(() => {
      if (document.visibilityState !== 'visible') return;
      const id = STEPS[step].id;
      if (id === 'shizuku' || id === 'adguardVpn' || id === 'adguard') void loadShizuku();
      if (id === 'adguardVpn') void probeExit();
    }, 2500);
    return () => clearInterval(timer);
  });

  // Read AdGuard VPN afresh each time its step is shown (an old result would look "done already").
  let probedStep = -1;
  $effect(() => {
    if (current.id !== 'adguardVpn') {
      probedStep = -1;
      return;
    }
    if (vpnApp?.installed && probedStep !== step) {
      probedStep = step;
      exit = null;
      void probeExit();
    }
  });

  // ---- actions ----
  async function act(task: () => Promise<unknown>) {
    busy = true;
    try {
      await task();
    } catch (e) {
      showError(e);
    } finally {
      busy = false;
      setTimeout(() => void hub.refresh(), 800);
    }
  }

  // The Android step with Shizuku: grant what the shell can grant, once each time the step is shown.
  // What fails stays on its own button below.
  let granting = $state(false);
  let grantedStep = -1;
  $effect(() => {
    if (current.id !== 'android') {
      grantedStep = -1;
      return;
    }
    if (!shizukuReady || grantedStep === step || isDone('android')) return;
    grantedStep = step;
    void grantAll();
  });

  async function grantAll() {
    granting = true;
    try {
      await native.grantWithShizuku();
      await settings.load();
      hub.status = await native.status();
    } catch {
      // The buttons below still work.
    } finally {
      granting = false;
    }
  }

  async function setStartOnBoot(on: boolean) {
    if (settings.value) await settings.save({ ...settings.value, startOnBoot: on }, { quiet: true });
  }

  async function requestShizuku() {
    try {
      shizuku = await native.shizukuRequest();
    } catch (e) {
      showError(e);
    }
  }

  async function install(app: CompanionApp) {
    // Most people skip these two: make sure the install is wanted (opened from the apps screen, it is)
    if (mode === 'first') {
      const ok = await ui.confirm({
        title: '必須ではありません。インストールしますか？',
        body: `${app.name} は使わなくても Pinohub は動作します。`,
        okLabel: 'インストール',
      });
      if (!ok) return;
    }
    installing = app.id;
    try {
      const r = await native.installCompanion(app.id);
      if (r.ok) ui.toast(`${app.name} v${r.version} をインストールしました`);
      else ui.toast(installErrorText(r.code, r.message), 'error');
    } catch (e) {
      showError(e);
    } finally {
      installing = null;
      void hub.refresh();
    }
  }

  const openCompanion = (id: CompanionApp['id']) => act(() => native.runAction(id === 'adguard' ? 'adguard_open' : 'adguard_vpn_open'));

  async function saveExit() {
    const port = parsePort(exitPort);
    if (port === null) return ui.toast('ポートは 1〜65535 で指定してください', 'error');
    if (!settings.value) await settings.load();
    if (!settings.value) return;
    const ok = await settings.save(
      { ...settings.value, exitEnabled: true, exitPort: port, exitUser: exitUser.trim(), exitPassword },
      { quiet: true },
    );
    if (ok) await probeExit();
  }

  async function readBackup() {
    busy = true;
    try {
      const r = await native.adguardReadBackup();
      if (r.cancelled) return;
      backup = { items: r.items, needsFix: r.needsFix };
      savedPath = null;
      imported = false;
      if (r.pinSet) await settings.load();
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      busy = false;
    }
  }

  async function saveFixed() {
    busy = true;
    try {
      savedPath = (await native.adguardSaveFixed()).path;
    } catch (e) {
      ui.toast(errorText(e), 'error');
    } finally {
      busy = false;
    }
  }

  const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

  /** Starts the service when needed, then asks for the device name and opens the login link. */
  async function login() {
    busy = true;
    try {
      if (hub.status?.state !== 'running') await native.start({ allowVpn: false });
      for (let i = 0; i < 40; i++) {
        const s = await native.status();
        hub.status = s;
        if (s.tailscale?.state === 'Running') return;
        if (s.tailscale?.authUrl) {
          loginUrl = s.tailscale.authUrl;
          return;
        }
        if (s.state === 'stopped' && i > 2) {
          ui.toast(s.lastError || '起動できませんでした', 'error');
          return;
        }
        await sleep(750);
      }
      ui.toast('ログインのリンクを取得できませんでした', 'error');
    } catch (e) {
      showError(e);
    } finally {
      busy = false;
    }
  }

  /** Starts AdGuard (Automation, with the password read from its settings file); else opens it. */
  async function startAdguard() {
    await act(async () => {
      const { ok } = await native.runAction('adguard_start');
      if (!ok) await native.runAction('adguard_open');
    });
  }

  const SOCKS_PATH = 'AdGuard VPN → 設定 → 一般設定 → 詳細設定 → 動作モード → SOCKS5';

  // The numbered steps of AdGuard; the later ones appear as the earlier ones are done.
  type AgStep = 'install' | 'export' | 'pick' | 'save' | 'import' | 'start';
  const agSteps = $derived.by((): AgStep[] => {
    const out: AgStep[] = ['install', 'export', 'pick'];
    if (backup?.needsFix) {
      out.push('save');
      if (savedPath) out.push('import');
    }
    if (backup && (!backup.needsFix || imported)) out.push('start');
    return out;
  });
  const agNo = (s: AgStep) => agSteps.indexOf(s) + 1;

  const levelIcon = (c: CheckItem) => (c.level === 'ok' ? CircleCheck : c.level === 'warn' ? CircleAlert : CircleX);
  const vpnHolder = $derived(status?.routing.adguard ? 'AdGuard' : 'pinohub');
</script>

{#snippet appRow(app: CompanionApp | undefined, id: CompanionApp['id'])}
  <div class="setting-row">
    <AppIcon icon={app?.icon} />
    <div class="setting-row-info">
      <div class="setting-row-name">1. インストール</div>
      <div class="setting-row-description">{app?.installed ? `v${app.version}` : '未導入'}</div>
    </div>
    <div class="setting-row-control">
      {#if app?.installed}
        <span class="pill pill-ok">インストール済み</span>
      {:else if installing === id}
        <StatusLine busy>インストール中</StatusLine>
      {:else if app}
        <Button variant="primary" icon={Download} disabled={!shizukuReady || installing !== null} onclick={() => install(app)}>
          インストール
        </Button>
      {/if}
    </div>
  </div>
{/snippet}

{#snippet openRow(name: string, path: string | undefined, app: CompanionApp, id: CompanionApp['id'])}
  <SettingRow {name} description={path}>
    {#snippet control()}
      <OpenAppButton icon={app.icon} name={app.name} onclick={() => openCompanion(id)} />
    {/snippet}
  </SettingRow>
{/snippet}

<section class="onboarding" aria-label="初期設定">
  <header class="ob-head">
    <div class="ob-progress" aria-hidden="true">
      {#each STEPS as s, i (s.id)}
        <span class="ob-dot" class:ob-dot-on={i <= step}></span>
      {/each}
    </div>
    <div class="ob-title-row">
      <h1 class="page-title grow">{current.title}</h1>
      <span class="small muted">{step + 1} / {STEPS.length}</span>
      {#if mode === 'again'}
        <IconButton label="閉じる" icon={X} onclick={onclose} />
      {/if}
    </div>
  </header>

  <div class="scroll ob-body">
    <div class="page-inner">
      {#if current.id === 'welcome'}
        <div class="ob-welcome">
          <img src="/icon.svg" alt="" width="96" height="96" />
          <p class="ob-lead">Pinohub へようこそ</p>
        </div>
      {:else if current.id === 'android'}
        {#if granting}
          <StatusLine busy>Shizuku で設定しています</StatusLine>
        {/if}
        {#if status}
          <Section title="必須">
            <SettingRow name="通知" icon={Bell}>
              {#snippet control()}
                {#if status.notifications}
                  <span class="pill pill-ok">許可済み</span>
                {:else}
                  <Button variant="primary" onclick={() => act(native.requestNotifications)}>許可する</Button>
                {/if}
              {/snippet}
            </SettingRow>
            <SettingRow name="電池の最適化から除外" icon={BatteryCharging}>
              {#snippet control()}
                {#if status.batteryUnrestricted}
                  <span class="pill pill-ok">除外済み</span>
                {:else}
                  <Button variant="primary" onclick={() => act(() => native.runAction('battery'))}>許可する</Button>
                {/if}
              {/snippet}
            </SettingRow>
            {#if settings.value}
              {@const value = settings.value}
              <SettingRow name="自動起動" icon={Power}>
                {#snippet control()}
                  <Toggle label="自動起動" checked={value.startOnBoot} disabled={settings.saving} onchange={setStartOnBoot} />
                {/snippet}
              </SettingRow>
            {/if}
          </Section>
        {:else}
          <StatusLine busy>読み込み中</StatusLine>
        {/if}
      {:else if current.id === 'shizuku'}
        {#if shizuku}
          <Section title="状態">
            <div class="setting-row">
              <AppIcon icon={shizuku.icon} />
              <div class="setting-row-info">
                <div class="setting-row-name">Shizuku</div>
                <div class="setting-row-description" class:ok-text={shizukuReady}>{SHIZUKU_TEXT[shizuku.state]}</div>
              </div>
              <div class="setting-row-control row">
                {#if shizuku.state === 'no_permission'}
                  <Button variant="primary" onclick={requestShizuku}>許可を求める</Button>
                {/if}
                {#if shizuku.manager}
                  <OpenAppButton icon={shizuku.icon} name="Shizuku" onclick={() => act(() => native.runAction('shizuku_open'))} />
                {/if}
              </div>
            </div>
          </Section>
          {#if shizuku.state === 'not_installed' || shizuku.state === 'too_old'}
            <Section title="どれか 1 つをインストール">
              {#each SHIZUKU_SOURCES as s (s.name)}
                <SettingRow name={s.name} description={s.note || undefined}>
                  {#snippet control()}
                    <Button icon={ExternalLink} onclick={() => openExternal(s.url)}>GitHub</Button>
                  {/snippet}
                </SettingRow>
              {/each}
            </Section>
          {/if}
        {:else}
          <StatusLine busy>確認中</StatusLine>
        {/if}
      {:else if current.id === 'adguardVpn'}
        <Section title="手順">
          {@render appRow(vpnApp, 'adguardVpn')}
          {#if !shizukuReady && !vpnApp?.installed}
            <StatusLine kind="warn">Shizuku が必要です</StatusLine>
          {/if}
          {#if vpnApp?.installed}
            {@render openRow('2. AdGuard VPN の初期設定', undefined, vpnApp, 'adguardVpn')}
            {@render openRow('3. 動作モードを SOCKS5 にする', SOCKS_PATH, vpnApp, 'adguardVpn')}
            <SettingRow name="4. ポート・ユーザー名・パスワードを入力" description="SOCKS5 の画面に表示されます" />
            <label class="field">
              <span class="field-label">ポート</span>
              <input class="input port" type="text" inputmode="numeric" bind:value={exitPort} />
            </label>
            <label class="field">
              <span class="field-label">ユーザー名</span>
              <input class="input" type="text" autocomplete="off" bind:value={exitUser} />
            </label>
            <label class="field">
              <span class="field-label">パスワード</span>
              <input class="input" type="text" autocomplete="off" spellcheck="false" bind:value={exitPassword} />
            </label>
            <div class="row">
              <span class="grow"></span>
              <Button variant="primary" disabled={settings.saving} onclick={saveExit}>保存</Button>
            </div>
            {@render openRow('5. 接続する', 'AdGuard VPN → ホーム → 接続する', vpnApp, 'adguardVpn')}
            {#if exit}
              <SettingRow name={exit.what} description={exit.fix || undefined} icon={levelIcon(exit)} class={`check-${exit.level}`} />
            {/if}
          {/if}
        </Section>
      {:else if current.id === 'adguard'}
        <Section title="手順">
          {@render appRow(adguardApp, 'adguard')}
          {#if !shizukuReady && !adguardApp?.installed}
            <StatusLine kind="warn">Shizuku が必要です</StatusLine>
          {/if}
          {#if adguardApp?.installed && adguardWorking(status)}
            <SettingRow name={ADGUARD_ARRIVES} icon={CircleCheck} class="check-ok" />
          {/if}
          {#if adguardApp?.installed}
            {@render openRow(`${agNo('export')}. 設定をエクスポート`, 'AdGuard → 設定 → ︙ → 設定のエクスポート', adguardApp, 'adguard')}
            <SettingRow name={`${agNo('pick')}. エクスポートしたファイルを選ぶ`}>
              {#snippet control()}
                <Button variant={backup ? 'default' : 'primary'} disabled={busy} onclick={readBackup}>選ぶ</Button>
              {/snippet}
            </SettingRow>
            {#if backup}
              {#each backup.items.filter((c) => c.level !== 'ok') as c (c.what)}
                <SettingRow name={c.what} description={c.fix || undefined} icon={levelIcon(c)} class={`check-${c.level}`} />
              {/each}
              {#if !backup.needsFix}
                <SettingRow name="直すところはありません" icon={CircleCheck} class="check-ok" />
              {:else}
                <SettingRow name={`${agNo('save')}. 直したファイルを保存`} description={savedPath ?? undefined}>
                  {#snippet control()}
                    <Button variant={savedPath ? 'default' : 'primary'} disabled={busy} onclick={saveFixed}>保存</Button>
                  {/snippet}
                </SettingRow>
                {#if savedPath}
                  {@render openRow(`${agNo('import')}. 直したファイルをインポート`, 'AdGuard → 設定 → ︙ → 設定のインポート', adguardApp, 'adguard')}
                  <SettingRow name="インポートしました">
                    {#snippet control()}
                      <Toggle label="インポートしました" bind:checked={imported} />
                    {/snippet}
                  </SettingRow>
                {/if}
              {/if}
            {/if}
            {#if agSteps.includes('start')}
              <SettingRow name={`${agNo('start')}. AdGuard を開始`}>
                {#snippet control()}
                  <Button variant="primary" disabled={busy} onclick={startAdguard}>開始</Button>
                {/snippet}
              </SettingRow>
            {/if}
          {/if}
        </Section>
      {:else if current.id === 'login'}
        <Section title="tailnet">
          <SettingRow
            name={status?.state === 'running' ? tailnetLabel(status.tailscale) || '起動中' : loggedIn ? 'ログイン済み' : 'ログインしていません'}
            description={status?.tailscale?.selfIps.length ? `${status.tailscale.selfName}  ${status.tailscale.selfIps[0]}` : undefined}
            icon={done ? CircleCheck : undefined}
            class={done ? 'check-ok' : ''}
          >
            {#snippet control()}
              {#if !done}
                <Button variant="primary" icon={LogIn} disabled={busy} onclick={login}>ログイン</Button>
              {/if}
            {/snippet}
          </SettingRow>
          {#if busy}<StatusLine busy>準備中</StatusLine>{/if}
        </Section>
      {:else if current.id === 'server' && status}
        {#if status.state !== 'running'}
          <Section title="常駐サービス">
            <ServiceStatus {status} />
          </Section>
        {/if}
        <ServerPicker />
      {:else if current.id === 'start' && status}
        <Section title="常駐サービス">
          <ServiceStatus {status} />
        </Section>
        <Section title="VPN の常時接続">
          <SettingRow name={`${vpnHolder} をオン`} description={`Android → VPN → ${vpnHolder} の歯車 → VPN の常時接続`} icon={ShieldCheck}>
            {#snippet control()}
              <Button onclick={() => act(() => native.runAction('vpn_settings'))}>VPN の設定</Button>
            {/snippet}
          </SettingRow>
        </Section>
      {/if}
    </div>
  </div>

  <footer class="ob-foot">
    {#if step > 0}
      <Button disabled={moving} onclick={() => void go(step - 1)}>戻る</Button>
    {/if}
    <span class="grow"></span>
    {#if current.skippable && !done}
      <Button disabled={moving} onclick={() => void go(step + 1)}>スキップ</Button>
    {/if}
    {#if last}
      <Button variant="primary" disabled={!done} onclick={finish}>完了</Button>
    {:else}
      <Button variant="primary" disabled={!done || moving} onclick={() => void go(step + 1)}>次へ</Button>
    {/if}
  </footer>
</section>

{#if loginUrl && status}
  <LoginDialog authUrl={loginUrl} hostname={status.hostname} onclose={() => (loginUrl = null)} />
{/if}

<style>
  .onboarding {
    height: 100%;
    display: flex;
    flex-direction: column;
  }
  .ob-head {
    padding: max(env(safe-area-inset-top), var(--space-4)) var(--space-7) var(--space-3);
    display: flex;
    flex-direction: column;
    gap: var(--space-4);
    max-width: 720px;
    width: 100%;
    margin: 0 auto;
    box-sizing: border-box;
  }
  .ob-progress {
    display: flex;
    gap: var(--space-2);
  }
  .ob-dot {
    flex: 1;
    height: 4px;
    border-radius: 2px;
    background: var(--border);
  }
  .ob-dot-on {
    background: var(--accent);
  }
  .ob-title-row {
    display: flex;
    align-items: center;
    gap: var(--space-4);
    min-height: 36px;
  }
  .ob-body {
    flex: 1;
    min-height: 0;
  }
  .ob-foot {
    display: flex;
    align-items: center;
    gap: var(--space-4);
    padding: var(--space-4) var(--space-7) max(env(safe-area-inset-bottom), var(--space-6));
    max-width: 720px;
    width: 100%;
    margin: 0 auto;
    box-sizing: border-box;
  }
  .ob-welcome {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--space-6);
    padding-top: 15vh;
  }
  .ob-welcome img {
    border-radius: 22%;
  }
  .ob-lead {
    margin: 0;
    font-size: var(--fs-lg);
    font-weight: var(--fw-bold);
  }
  .ok-text {
    color: var(--success);
  }
  .port {
    max-width: 8em;
  }
</style>
