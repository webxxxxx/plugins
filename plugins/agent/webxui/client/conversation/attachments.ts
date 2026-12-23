/** 附件选择/读取/校验；组件只产生语义事件，上传由 controller 经 #154 capability 完成。 */
export interface AttachmentItem {
  readonly id: string;
  readonly name: string;
  readonly size: number;
  readonly type: string;
  readonly status: "reading" | "staged" | "uploading" | "error" | "done" | "cancelled";
  readonly progress?: number;
  readonly error?: string;
  readonly dataBase64?: string;
}

export interface StagedAttachmentItem {
  readonly id: string;
  readonly name: string;
  readonly size: number;
  readonly type: string;
  readonly status: "reading" | "staged" | "error";
  readonly error?: string;
  readonly dataBase64?: string;
}

export interface AttachmentLimits {
  readonly accept?: string;
  readonly maxSize?: number;
}

const MIME_ALIASES: Readonly<Record<string, readonly string[]>> = {
  ".txt": ["text/plain"],
  ".md": ["text/markdown", "text/plain"],
  ".json": ["application/json"],
  ".png": ["image/png"],
  ".jpg": ["image/jpeg"],
  ".jpeg": ["image/jpeg"],
  ".pdf": ["application/pdf"],
};

function matchesAccept(file: File, accept: string | undefined): boolean {
  if (accept === undefined || accept.trim() === "") return true;
  return accept.split(",").map((item) => item.trim().toLowerCase()).some((rule) => {
    if (rule === "") return false;
    if (rule === "*/*") return true;
    if (rule.startsWith(".")) {
      return file.name.toLowerCase().endsWith(rule) ||
        (MIME_ALIASES[rule] ?? []).includes(file.type.toLowerCase());
    }
    if (rule.endsWith("/*")) return file.type.toLowerCase().startsWith(rule.slice(0, -1));
    return file.type.toLowerCase() === rule;
  });
}

export function validateAttachment(file: File, limits: AttachmentLimits = {}): string | undefined {
  if (limits.maxSize !== undefined && limits.maxSize > 0 && file.size > limits.maxSize) {
    return `文件 ${file.name} 超过大小限制（${limits.maxSize} 字节）`;
  }
  if (!matchesAccept(file, limits.accept)) {
    return `文件 ${file.name} 类型不受支持（${limits.accept}）`;
  }
  return undefined;
}

export function readFileBase64(file: File, signal?: AbortSignal): Promise<string> {
  return new Promise((resolve, reject) => {
    if (signal?.aborted === true) {
      reject(new DOMException("取消读取", "AbortError"));
      return;
    }
    let reader: FileReader | undefined;
    let settled = false;
    const finish = (action: () => void): void => {
      if (settled) return;
      settled = true;
      signal?.removeEventListener("abort", onAbort);
      action();
    };
    const onAbort = (): void => {
      reader?.abort();
      finish(() => reject(new DOMException("取消读取", "AbortError")));
    };
    signal?.addEventListener("abort", onAbort, { once: true });
    if (typeof FileReader !== "undefined") {
      reader = new FileReader();
      reader.onload = () => {
        const result = typeof reader?.result === "string" ? reader.result : "";
        const comma = result.indexOf(",");
        finish(() => resolve(comma >= 0 ? result.slice(comma + 1) : result));
      };
      reader.onerror = () => {
        finish(() => reject(reader?.error ?? new Error("读取文件失败")));
      };
      reader.onabort = () => {
        finish(() => reject(new DOMException("取消读取", "AbortError")));
      };
      reader.readAsDataURL(file);
      return;
    }
    void file.arrayBuffer().then(
      (buffer) => {
        const bytes = new Uint8Array(buffer);
        let binary = "";
        for (const byte of bytes) binary += String.fromCharCode(byte);
        finish(() => resolve(btoa(binary)));
      },
      (error: unknown) => {
        finish(() => reject(error instanceof Error ? error : new Error(String(error))));
      },
    );
    // 没有 FileReader 时仍让 abort 立即生效（读操作本身不可取消，但结果被丢弃）。
  });
}

export interface BlobUploadRuntime {
  blob(
    capability: string,
    input?: unknown,
    options?: { readonly signal?: AbortSignal; readonly caller?: string },
  ): Promise<unknown>;
}

/** controller 侧上传入口：文件 bytes 走 #154 blob capability，文档不暴露 URL/密钥。 */
export function uploadAttachmentWithCapability(
  runtime: BlobUploadRuntime,
  capability: string,
  attachment: Pick<AttachmentItem, "id" | "name" | "size" | "type" | "dataBase64">,
  options: { readonly signal?: AbortSignal; readonly caller?: string } = {},
): Promise<unknown> {
  return runtime.blob(
    capability,
    {
      id: attachment.id,
      name: attachment.name,
      size: attachment.size,
      type: attachment.type,
      dataBase64: attachment.dataBase64 ?? "",
    },
    options,
  );
}
