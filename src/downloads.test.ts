import { describe, expect, it } from 'vitest';
import { downloadActions, estimateDownloadEta, formatDownloadBytes } from './downloads';

describe('download presentation helpers', () => {
  it('formats byte counts and handles unknown values', () => {
    expect(formatDownloadBytes(0)).toBe('۰ بایت');
    expect(formatDownloadBytes(1024)).toBe('1.0 KB');
    expect(formatDownloadBytes(Number.NaN)).toBe('۰ بایت');
  });

  it('estimates remaining time only when size and speed are known', () => {
    expect(estimateDownloadEta(1000, 250, 150)).toBe(5);
    expect(estimateDownloadEta(null, 250, 150)).toBeNull();
    expect(estimateDownloadEta(1000, 250, 0)).toBeNull();
    expect(estimateDownloadEta(1000, 1200, 100)).toBe(0);
  });

  it('exposes controls appropriate to each job state', () => {
    expect(downloadActions('QUEUED')).toEqual({
      canPause: true, canResume: false, canCancel: true, canRetry: false,
    });
    expect(downloadActions('PAUSED').canResume).toBe(true);
    expect(downloadActions('COMPLETED').canCancel).toBe(false);
    expect(downloadActions('INTERRUPTED').canRetry).toBe(true);
    expect(downloadActions('FAILED').canRetry).toBe(true);
  });
});
