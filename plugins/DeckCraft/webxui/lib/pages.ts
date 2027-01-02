import type { Component } from "svelte";

const modules = import.meta.glob("../pages/*.svelte", { eager: true }) as Record<
  string,
  { default: Component }
>;

export const pages: Record<string, Component> = Object.fromEntries(
  Object.entries(modules).map(([path, module]) => [
    path.replace(/^.*\/pages\//, "").replace(/\.svelte$/, ""),
    module.default,
  ]),
);
