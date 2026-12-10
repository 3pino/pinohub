import { describe, expect, it } from 'vitest';
import { checkSummary, parsePort, sortChecks, tailnetLabel } from './checks';
import type { CheckItem, TailscaleStatus } from './native';

const item = (level: CheckItem['level'], what: string = level): CheckItem => ({ level, what, fix: '', action: '', actionLabel: '' });

const ts = (over: Partial<TailscaleStatus>): TailscaleStatus => ({
  state: 'Running',
  stateText: '',
  network: '',
  selfName: '',
  selfIps: [],
  authUrl: '',
  health: [],
  peers: [],
  error: '',
  ...over,
});

describe('checkSummary', () => {
  it('counts problems and warnings', () => {
    expect(checkSummary([item('bad'), item('warn'), item('ok'), item('bad')])).toEqual({ kind: 'error', text: '要対応 2 件・注意 1 件' });
    expect(checkSummary([item('warn'), item('ok')])).toEqual({ kind: 'warn', text: '注意 1 件' });
    expect(checkSummary([item('ok')]).kind).toBe('ok');
    expect(checkSummary([]).kind).toBe('ok');
  });
});

describe('sortChecks', () => {
  it('puts problems first and keeps the order within a level', () => {
    const sorted = sortChecks([item('ok', 'a'), item('bad', 'b'), item('warn', 'c'), item('bad', 'd')]);
    expect(sorted.map((i) => i.what)).toEqual(['b', 'd', 'c', 'a']);
  });
});

describe('tailnetLabel', () => {
  it('describes the states', () => {
    expect(tailnetLabel(null)).toBe('');
    expect(tailnetLabel(ts({ network: 'example.ts.net' }))).toBe('つながっています（example.ts.net）');
    expect(tailnetLabel(ts({ state: 'NeedsLogin' }))).toBe('ログインが必要です');
    expect(tailnetLabel(ts({ state: '' }))).toBe('起動しています');
    expect(tailnetLabel(ts({ error: 'boom' }))).toBe('状態を読めません（boom）');
  });
});

describe('parsePort', () => {
  it('accepts whole numbers in range only', () => {
    expect(parsePort('1081')).toBe(1081);
    expect(parsePort(' 80 ')).toBe(80);
    expect(parsePort('80', 1024)).toBeNull();
    expect(parsePort('65536')).toBeNull();
    expect(parsePort('12a')).toBeNull();
    expect(parsePort('')).toBeNull();
  });
});
