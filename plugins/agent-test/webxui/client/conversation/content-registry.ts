import type { Component } from "svelte";
import type { MarkdownCodeBlock } from "./markdown";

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
  readonly match?: (block: MarkdownCodeBlock, context: { readonly messageId: string }) => boolean;
  readonly component: Component<ContentRenderContext>;
}

/** 可扩展内容丰富渲染 registry；核心只带代码块 fallback，不内置 Mermaid/KaTeX。 */
export class ContentRendererRegistry {
  private readonly items: ContentRenderer[] = [];

  register(renderer: ContentRenderer): () => void {
    this.items.push(renderer);
    return () => {
      const index = this.items.indexOf(renderer);
      if (index >= 0) this.items.splice(index, 1);
    };
  }

  resolve(block: MarkdownCodeBlock, messageId: string): ContentRenderer | undefined {
    return this.items.find((renderer) =>
      renderer.match !== undefined
        ? renderer.match(block, { messageId })
        : (renderer.languages ?? []).includes(block.language),
    );
  }

  list(): readonly ContentRenderer[] {
    return [...this.items];
  }
}

export const contentRenderers = new ContentRendererRegistry();

export function registerContentRenderer(renderer: ContentRenderer): () => void {
  return contentRenderers.register(renderer);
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

/** 行内/块级公式渲染 registry；核心只保留原始文本 fallback。 */
export class MathRendererRegistry {
  private readonly items: MathRenderer[] = [];

  register(renderer: MathRenderer): () => void {
    this.items.push(renderer);
    return () => {
      const index = this.items.indexOf(renderer);
      if (index >= 0) this.items.splice(index, 1);
    };
  }

  resolve(): MathRenderer | undefined {
    return this.items[0];
  }

  list(): readonly MathRenderer[] {
    return [...this.items];
  }
}

export const mathRenderers = new MathRendererRegistry();

export function registerMathRenderer(renderer: MathRenderer): () => void {
  return mathRenderers.register(renderer);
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

/** 最终 Markdown DOM 增强扩展（文本级增强等）；仅用于非流式消息。 */
export class MarkdownEnhancerRegistry {
  private readonly items: MarkdownEnhancer[] = [];
  private readonly listeners = new Set<() => void>();
  private revision = 0;

  register(enhancer: MarkdownEnhancer): () => void {
    this.items.push(enhancer);
    this.revision += 1;
    return () => {
      const index = this.items.indexOf(enhancer);
      if (index >= 0) this.items.splice(index, 1);
      this.revision += 1;
    };
  }

  list(): readonly MarkdownEnhancer[] {
    return [...this.items];
  }

  subscribe(listener: () => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  get version(): number {
    return this.revision;
  }

  refresh(): void {
    this.revision += 1;
    for (const listener of [...this.listeners]) {
      try {
        listener();
      } catch (error) {
        console.warn("Markdown 增强监听器失败", error);
      }
    }
  }
}

export const markdownEnhancers = new MarkdownEnhancerRegistry();

export function registerMarkdownEnhancer(enhancer: MarkdownEnhancer): () => void {
  return markdownEnhancers.register(enhancer);
}

export function refreshMarkdownEnhancers(): void {
  markdownEnhancers.refresh();
}
