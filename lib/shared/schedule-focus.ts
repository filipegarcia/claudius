/**
 * The job and run the Schedule page opens on: `?job=<id>&run=<id>`, where a
 * finished run's notification lands (`notificationPath`,
 * lib/shared/notification-jump.ts; rust/TODO.md U15a4). The TS has no page
 * per run, so the page selects the job, opens that run in its detail and
 * scrolls it into view.
 */
export type ScheduleFocus = { job: string | null; run: string | null };

/** The focus a URL's query names; `null` without a `job` (a `run` alone names nothing). */
export function readScheduleFocus(
  params: { get(name: string): string | null } | null | undefined,
): ScheduleFocus | null {
  const job = params?.get("job") || null;
  if (!job) return null;
  return { job, run: params?.get("run") || null };
}

/**
 * What the page's first jobs reply does with the focus: the job to select
 * and the run to open when the reply holds that job, else `null` (the page
 * picks its first job as it always does). An unknown run still opens the
 * job, with no run picked.
 */
export function applyScheduleFocus(
  jobs: readonly { id: string }[],
  focus: ScheduleFocus | null,
): { job: string; run: string | null } | null {
  if (!focus?.job || !jobs.some((j) => j.id === focus.job)) return null;
  return { job: focus.job, run: focus.run };
}
