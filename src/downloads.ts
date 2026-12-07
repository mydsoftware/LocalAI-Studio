export type DownloadActions = {
  canPause: boolean;
  canResume: boolean;
  canCancel: boolean;
  canRetry: boolean;
};

export function formatDownloadBytes(value: number | null | undefined): string {
  if (value == null || !Number.isFinite(value) || value <= 0) return '۰ بایت';
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  const index = Math.min(Math.floor(Math.log(value) / Math.log(1024)), units.length - 1);
  return `${(value / Math.pow(1024, index)).toFixed(1)} ${units[index]}`;
}

export function estimateDownloadEta(
  totalBytes: number | null | undefined,
  downloadedBytes: number,
  speedBytesPerSecond: number,
): number | null {
  if (totalBytes == null || !Number.isFinite(totalBytes) || totalBytes <= 0 ||
      !Number.isFinite(speedBytesPerSecond) || speedBytesPerSecond <= 0) return null;
  return Math.ceil(Math.max(0, totalBytes - Math.max(0, downloadedBytes)) / speedBytesPerSecond);
}

export function downloadActions(status: string): DownloadActions {
  return {
    canPause: status === 'QUEUED' || status === 'DOWNLOADING',
    canResume: status === 'PAUSED',
    canCancel: status === 'QUEUED' || status === 'DOWNLOADING' || status === 'PAUSED',
    canRetry: status === 'FAILED' || status === 'INTERRUPTED' || status === 'CANCELLED',
  };
}
