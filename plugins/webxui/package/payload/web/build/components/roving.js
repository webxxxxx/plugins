function nextEnabledIndex(enabled, current, key) {
  const position = enabled.indexOf(current);
  if (position < 0) return void 0;
  switch (key) {
    case "ArrowRight":
    case "ArrowDown":
      return enabled[(position + 1) % enabled.length];
    case "ArrowLeft":
    case "ArrowUp":
      return enabled[(position - 1 + enabled.length) % enabled.length];
    case "Home":
      return enabled[0];
    case "End":
      return enabled[enabled.length - 1];
    default:
      return void 0;
  }
}
export {
  nextEnabledIndex
};
