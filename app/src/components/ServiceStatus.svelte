<script lang="ts">
  import CircleAlert from '@lucide/svelte/icons/circle-alert';
  import CircleCheck from '@lucide/svelte/icons/circle-check';
  import CircleX from '@lucide/svelte/icons/circle-x';
  import Play from '@lucide/svelte/icons/play';
  import Power from '@lucide/svelte/icons/power';
  import RotateCw from '@lucide/svelte/icons/rotate-cw';
  import Button from '@3pino/ui-kit-web/Button.svelte';
  import SettingRow from '@3pino/ui-kit-web/SettingRow.svelte';
  import { routeGroups, serviceLabel, serviceLevel, sortChecks } from '../lib/checks';
  import { isVpnProblem } from '../lib/errors';
  import { hub } from '../lib/hub.svelte';
  import { native, type CheckItem, type CheckLevel, type HubStatus } from '../lib/native';
  import { showError } from '../lib/showError';
  import { ui } from '../lib/ui.svelte';

  // The resident service: its state with start/stop, the problems under it, and the route
  // (home, and the last step of the first-run setup).
  let { status }: { status: HubStatus } = $props();

  const running = $derived(status.state === 'running');
  // Only the problems are listed (under the service state); when there are none, the state has a check mark.
  const problems = $derived(sortChecks(status.checks).filter((c) => c.level !== 'ok'));
  const level = $derived(serviceLevel(status));
  // Starting, settling after a start, or stopping: the row's name says which, and its icon is the loader
  const changing = $derived(status.state === 'starting' || status.state === 'stopping' || (running && status.settling));

  let busy = $state(false);

  async function run(task: () => Promise<unknown>) {
    busy = true;
    try {
      await task();
    } catch (e) {
      showError(e);
    } finally {
      busy = false;
      void hub.refresh();
    }
  }

  async function start() {
    if (!status.notifications) await native.requestNotifications().catch(() => {});
    await run(native.start);
  }

  async function stop() {
    const ok = await ui.confirm({
      title: '常駐サービスを停止しますか？',
      body: status.routing.adguard ? '停止している間は、AdGuard 経由の通信も停止します。' : '停止している間は、tailnet に接続できません。',
      okLabel: '停止',
      danger: true,
    });
    if (ok) await run(native.stop);
  }

  async function runAction(c: CheckItem) {
    if (c.action === 'settings_tunnel') return ui.openSettings('tunnel');
    await runNative(c.action);
  }

  /** A HubPlugin action; those that drive AdGuard need its Automation password. */
  async function runNative(action: string) {
    await run(async () => {
      const { ok } = await native.runAction(action);
      if (!ok && action === 'battery') {
        ui.toast('オフにできませんでした。Shizuku が動作中かを確認してください', 'error');
      } else if (!ok) {
        ui.toast('自動化のパスワードが必要です', 'error', {
          label: '設定する',
          run: () => ui.openSettings('adguard'),
        });
      }
    });
  }

  const levelIcon = (l: CheckLevel) => (l === 'ok' ? CircleCheck : l === 'warn' ? CircleAlert : CircleX);
</script>

<SettingRow
  name={serviceLabel(status)}
  description={running ? undefined : status.lastError}
  icon={level ? levelIcon(level) : undefined}
  busy={changing}
  class={level ? `check-${level}` : ''}
>
  {#snippet control()}
    <div class="row">
      {#if status.state === 'stopped'}
        {#if isVpnProblem(status.lastError)}
          <Button disabled={busy} onclick={() => runNative('vpn_settings')}>VPN の設定</Button>
        {/if}
        <Button variant="primary" icon={Play} disabled={busy} onclick={start}>起動</Button>
      {:else}
        <Button icon={RotateCw} disabled={busy} onclick={() => run(native.restart)}>再起動</Button>
        <Button icon={Power} disabled={busy} onclick={stop}>停止</Button>
      {/if}
    </div>
  {/snippet}
</SettingRow>
{#each level ? problems : [] as c (c.what)}
  <SettingRow name={c.what} description={c.fix || undefined} icon={levelIcon(c.level)} class={`check-${c.level}`}>
    {#snippet control()}
      {#if c.action}
        <Button variant="primary" disabled={busy} onclick={() => runAction(c)}>{c.actionLabel}</Button>
      {/if}
    {/snippet}
  </SettingRow>
{/each}
{#if running}
  <dl class="route">
    {#each routeGroups(status.routing) as g (g.name)}
      <dt>{g.name}</dt>
      <dd>
        <ol>
          {#each g.steps as s (s)}
            <li>{s}</li>
          {/each}
        </ol>
      </dd>
    {/each}
  </dl>
{/if}

<style>
  .route {
    margin: 0;
    display: grid;
    grid-template-columns: auto 1fr;
    gap: var(--space-4) var(--space-5);
    font-size: var(--fs-sm);
  }
  .route dt {
    color: var(--text-muted);
  }
  .route dd {
    margin: 0;
  }
  .route ol {
    margin: 0;
    padding-left: 1.4em;
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
  }
</style>
