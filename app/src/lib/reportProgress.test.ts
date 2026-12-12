import { describe, expect, it } from 'vitest';
import type { ReportProgress } from './native';
import { showProgress } from './reportProgress';

const reply = (over: Partial<ReportProgress>): ReportProgress => ({ running: true, done: 3, total: 10, percent: 30, label: 'x', ...over });

describe('showProgress', () => {
  it('shows an answer while the report is being made', () => {
    expect(showProgress(true, reply({}))).toBe(true);
  });

  it('ignores an answer that arrives after the report has finished', () => {
    expect(showProgress(false, reply({}))).toBe(false);
    expect(showProgress(false, reply({ running: false, percent: 100 }))).toBe(false);
  });

  it('ignores the state left by the last report', () => {
    // Asked before the new report began: not running, 100 percent
    expect(showProgress(true, reply({ running: false, done: 10, percent: 100 }))).toBe(false);
  });
});
