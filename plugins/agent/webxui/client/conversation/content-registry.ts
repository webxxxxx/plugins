import type { Component } from "svelte";
import type { MarkdownCodeBlock } from "./markdown";

export interface ContentRenderContext {
  readonly language: string;
  readonly code: string;
  readonly messageId: string;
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
