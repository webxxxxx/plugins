// 附件列表渲染：图片附件显示缩略图，点击交给调用方打开预览；非图片保持文件名按钮。

export function isImageAttachment(attachment) {
  const mime = String(attachment?.mime || "").toLowerCase();
  if (mime.startsWith("image/")) return true;
  return /\.(png|jpe?g|webp|gif|bmp|avif)$/i.test(String(attachment?.name || ""));
}

export function renderAttachmentList(container, attachments, { onOpen, blobIdFor }) {
  const rows = Array.isArray(attachments) ? attachments : [];
  const hasImages = rows.some(isImageAttachment);
  container.hidden = rows.length === 0;
  container.classList.toggle("has-images", hasImages);
  container.replaceChildren(
    ...rows.map((attachment) => {
      const item = document.createElement("li");
      const name = attachment.name || "附件";
      const image = isImageAttachment(attachment);
      item.className = `wb-attachment${image ? " is-image" : ""}`;
      if (image) {
        const open = document.createElement("button");
        open.type = "button";
        open.className = "wb-attachment-thumb";
        open.title = name;
        open.setAttribute("aria-label", `查看图片 ${name}`);
        const frame = document.createElement("span");
        frame.className = "wb-attachment-thumb-frame";
        const img = document.createElement("img");
        img.alt = name;
        img.loading = "lazy";
        frame.append(img);
        const caption = document.createElement("span");
        caption.className = "wb-attachment-caption";
        caption.textContent = name;
        caption.title = name;
        open.append(frame, caption);
        open.addEventListener("click", () => onOpen(attachment));
        item.append(open);
        void blobIdFor(attachment)
          .then((blobId) => {
            if (!item.isConnected) return;
            img.src = `/api/v1/blobs/${blobId}`;
          })
          .catch(() => {
            if (!item.isConnected) return;
            img.hidden = true;
            frame.classList.add("is-error");
            frame.textContent = "无法读取";
          });
      } else {
        const open = document.createElement("button");
        open.type = "button";
        open.className = "wb-btn wb-attachment-name";
        open.textContent = name;
        open.title = name;
        open.addEventListener("click", () => onOpen(attachment));
        item.append(open);
      }
      return item;
    }),
  );
}
