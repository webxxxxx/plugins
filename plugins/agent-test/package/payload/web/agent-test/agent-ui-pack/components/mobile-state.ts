export type MobileState = {
  sidebarOpen: boolean;
  composerOpen: boolean;
};

const state: MobileState = { sidebarOpen: false, composerOpen: false };
const listeners = new Set<() => void>();

export function getMobileState(): MobileState {
  return state;
}

export function setMobileState(patch: Partial<MobileState>): void {
  Object.assign(state, patch);
  for (const listener of listeners) listener();
}

export function subscribeMobile(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}
