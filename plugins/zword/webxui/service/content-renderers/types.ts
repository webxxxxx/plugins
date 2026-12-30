/**
 * contentRenderers 服务契约：fenced code、行内/块级公式与 Markdown DOM enhancer。
 * 组件只依赖这里的只读解析接口；注册与生命周期由服务实现负责。
 */
import type { Component } from "svelte";

export interface ContentCodeBlock {
  readonly type: "code";
  readonly language: string;
  readonly code: string;
  readonly closed: boolean;
}

export interface ContentRenderContext {
  readonly language: string;
  readonly code: string;
  readonly messageId: string;
  readonly messageIndex?: number;
  readonly streaming?: boolean;
  readonly closed?: boolean;
  readonly onCopy: (text: string) => void;
  readonly onDownload: (text: string, filename: string) => void;
}

export interface ContentRenderer {
  readonly id: string;
  /** 匹配哪些 fence language；省略时用 match 判断。 */
  readonly languages?: readonly string[];
  readonly match?: (block: ContentCodeBlock, context: { readonly messageId: string }) => boolean;
  readonly component: Component<ContentRenderContext>;
}

export interface MathRenderContext {
  readonly code: string;
  readonly display: boolean;
  readonly messageId: string;
  readonly messageIndex?: number;
  readonly streaming?: boolean;
}

export interface MathRenderer {
  readonly id: string;
  readonly component: Component<MathRenderContext>;
}

export interface MarkdownEnhanceContext {
  readonly root: HTMLElement;
  readonly content: string;
  readonly messageId: string;
  readonly messageIndex?: number;
  readonly streaming: boolean;
}

export interface MarkdownEnhancer {
  readonly id: string;
  enhance(root: HTMLElement, context: MarkdownEnhanceContext): void | (() => void);
}

export interface ContentRenderersService {
  registerRenderer(renderer: ContentRenderer): () => void;
  registerMathRenderer(renderer: MathRenderer): () => void;
  registerMarkdownEnhancer(enhancer: MarkdownEnhancer): () => void;
  resolveRenderer(block: ContentCodeBlock, messageId: string): ContentRenderer | undefined;
  resolveMathRenderer(): MathRenderer | undefined;
  listMarkdownEnhancers(): readonly MarkdownEnhancer[];
  subscribe(listener: () => void): () => void;
  dispose(): void;
}
