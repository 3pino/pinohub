import type { ReportProgress } from './native';

/**
 * Whether an answer about the report's progress is to be shown. It is not when the report has
 * already finished (an answer sent just before the end can arrive after it), nor when the answer
 * is about no report running (it is the state left by the last one, or the report has not begun).
 */
export function showProgress(reportActive: boolean, reply: ReportProgress): boolean {
  return reportActive && reply.running;
}
