// Ordering barriers, not write grants: Core remains authoritative for every edit.
export type ApprovalDecision =
  | 'allow-once'
  | 'allow-always'
  | 'deny'
  | 'timeout'
  | 'cancelled';

type DecisionOutcome = { ok: true; allowed: boolean } | { ok: false; error: unknown };
type ApprovalEntry = {
  expiresAt: number;
  completion: Promise<DecisionOutcome> | null;
  settled: boolean;
  timeoutError: Error | null;
};
export type ApprovalResolution = {
  onResolution(decision: ApprovalDecision): Promise<void>;
};

const MAX_ENTRIES = 64;
const MAX_ACK_WAIT_MS = 11000;
const failure = (code: string): Error => new Error(code);

/** Await Core acknowledgement even when the native host only notifies resolution. */
export class ApprovalAcknowledgements {
  private readonly entries = new Map<string, ApprovalEntry>();

  constructor(private readonly acknowledgementTimeoutMs = MAX_ACK_WAIT_MS) {
    if (
      !Number.isSafeInteger(acknowledgementTimeoutMs)
      || acknowledgementTimeoutMs < 1
      || acknowledgementTimeoutMs > MAX_ACK_WAIT_MS
    ) {
      throw failure('INVALID_APPROVAL_TIMEOUT');
    }
  }

  reserve(
    approvalKey: string,
    expiresAt: number,
    assertInvocationCurrent: () => void,
    submitDecision: (decision: 'allow-once' | 'deny') => Promise<void>,
    consumePreview?: () => void,
  ): ApprovalResolution {
    if (!Number.isFinite(expiresAt) || expiresAt <= Date.now()) {
      throw failure('PREVIEW_EXPIRED');
    }
    for (const [key, entry] of this.entries) {
      if (entry.expiresAt <= Date.now()) this.entries.delete(key);
    }
    const previous = this.entries.get(approvalKey);
    if (previous !== undefined && !previous.settled) throw failure('APPROVAL_PENDING');
    if (previous === undefined && this.entries.size >= MAX_ENTRIES) {
      throw failure('APPROVAL_CAPACITY');
    }
    const entry: ApprovalEntry = { expiresAt, completion: null, settled: false, timeoutError: null };
    this.entries.set(approvalKey, entry);

    return {
      onResolution: decision => this.resolveDecision(
        entry, decision, assertInvocationCurrent, submitDecision, consumePreview,
      ),
    };
  }

  private resolveDecision(
    entry: ApprovalEntry,
    decision: ApprovalDecision,
    assertInvocationCurrent: () => void,
    submitDecision: (decision: 'allow-once' | 'deny') => Promise<void>,
    consumePreview?: () => void,
  ): Promise<void> {
    if (entry.completion !== null) {
      return Promise.reject(failure('APPROVAL_ALREADY_RESOLVED'));
    }
    // Register synchronously: the SDK can execute the tool before Core acknowledges.
    const completion = Promise.resolve().then(async () => {
      consumePreview?.();
      assertInvocationCurrent();
      if (entry.expiresAt <= Date.now()) throw failure('PREVIEW_EXPIRED');
      if (decision !== 'allow-once' && decision !== 'deny') {
        throw failure('APPROVAL_DENIED');
      }
      await submitDecision(decision);
      assertInvocationCurrent();
    });
    entry.completion = completion.then<DecisionOutcome, DecisionOutcome>(
      () => {
        entry.settled = true;
        return { ok: true, allowed: decision === 'allow-once' };
      },
      (error: unknown) => {
        entry.settled = true;
        return { ok: false, error };
      },
    );
    return completion;
  }

  async wait(approvalKey: string, assertInvocationCurrent: () => void): Promise<void> {
    const entry = this.entries.get(approvalKey);
    if (entry === undefined) return; // Absence grants nothing; Core must still approve.
    this.assertApprovalCurrent(entry, assertInvocationCurrent);
    if (entry.completion === null) throw failure('APPROVAL_PENDING');

    const decision = await this.waitWithDeadline(entry, entry.completion);
    this.assertApprovalCurrent(entry, assertInvocationCurrent);
    if (!decision.ok) throw decision.error;
    if (!decision.allowed) throw failure('APPROVAL_DENIED');
    if (this.entries.get(approvalKey) === entry) this.entries.delete(approvalKey);
  }

  private assertApprovalCurrent(
    entry: ApprovalEntry,
    assertInvocationCurrent: () => void,
  ): void {
    assertInvocationCurrent();
    if (entry.expiresAt <= Date.now()) throw failure('PREVIEW_EXPIRED');
    if (entry.timeoutError !== null) throw entry.timeoutError;
  }

  private async waitWithDeadline(
    entry: ApprovalEntry,
    completion: Promise<DecisionOutcome>,
  ): Promise<DecisionOutcome> {
    let timer: ReturnType<typeof setTimeout> | undefined;
    try {
      const deadline = new Promise<DecisionOutcome>((resolve) => {
        timer = setTimeout(() => {
          const code = entry.expiresAt <= Date.now()
            ? 'PREVIEW_EXPIRED'
            : 'APPROVAL_ACK_OUTCOME_UNKNOWN';
          // A late success cannot reopen a barrier already reported as unknown.
          const error = entry.timeoutError ?? failure(code);
          entry.timeoutError = error;
          resolve({ ok: false, error });
        }, Math.min(this.acknowledgementTimeoutMs, entry.expiresAt - Date.now()));
      });
      return await Promise.race([completion, deadline]);
    } finally {
      if (timer !== undefined) clearTimeout(timer);
    }
  }
}
