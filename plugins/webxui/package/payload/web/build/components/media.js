function mediaEventContext(event) {
  const media = event.currentTarget;
  if (media === null) return { currentTime: 0, duration: 0 };
  return {
    currentTime: Number.isFinite(media.currentTime) ? media.currentTime : 0,
    duration: Number.isFinite(media.duration) ? media.duration : 0
  };
}
export {
  mediaEventContext
};
