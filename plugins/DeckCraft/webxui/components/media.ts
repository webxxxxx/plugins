/**
 * 媒体事件（play/pause/ended）的 payload：当前进度与总时长。
 *
 * duration 在 metadata 未加载时是 NaN，统一收敛成 0，避免宿主收到 NaN。
 */
export function mediaEventContext(event: Event): {
  readonly currentTime: number;
  readonly duration: number;
} {
  const media = event.currentTarget as HTMLMediaElement | null;
  if (media === null) return { currentTime: 0, duration: 0 };
  return {
    currentTime: Number.isFinite(media.currentTime) ? media.currentTime : 0,
    duration: Number.isFinite(media.duration) ? media.duration : 0,
  };
}
