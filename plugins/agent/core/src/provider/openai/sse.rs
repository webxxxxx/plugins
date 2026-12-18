/// 最小的 SSE 字节流解析器：只聚合 `data:` 字段，按空行分发事件。
pub(super) struct SseParser {
    buffer: Vec<u8>,
    data_lines: Vec<String>,
}

impl SseParser {
    pub(super) fn new() -> Self {
        Self {
            buffer: Vec::new(),
            data_lines: Vec::new(),
        }
    }

    pub(super) fn feed(&mut self, chunk: &[u8], events: &mut Vec<String>) {
        self.buffer.extend_from_slice(chunk);
        while let Some((index, separator_len)) = find_line_end(&self.buffer) {
            let line_bytes: Vec<u8> = self.buffer[..index].to_vec();
            self.buffer.drain(..index + separator_len);
            let line = String::from_utf8_lossy(&line_bytes).into_owned();
            self.process_line(&line, events);
        }
    }

    pub(super) fn finish(&mut self, events: &mut Vec<String>) {
        if !self.buffer.is_empty() {
            let remaining = std::mem::take(&mut self.buffer);
            let line = String::from_utf8_lossy(&remaining).into_owned();
            self.process_line(&line, events);
        }
        if !self.data_lines.is_empty() {
            events.push(std::mem::take(&mut self.data_lines).join("\n"));
        }
    }

    fn process_line(&mut self, line: &str, events: &mut Vec<String>) {
        let line = line.trim_end_matches('\r');
        let line = line.strip_prefix('\u{feff}').unwrap_or(line);
        if line.is_empty() {
            if !self.data_lines.is_empty() {
                events.push(std::mem::take(&mut self.data_lines).join("\n"));
            }
            return;
        }
        if let Some(rest) = line.strip_prefix("data:") {
            let data = rest.strip_prefix(' ').unwrap_or(rest);
            self.data_lines.push(data.to_string());
        }
    }
}

fn find_line_end(buffer: &[u8]) -> Option<(usize, usize)> {
    for (index, byte) in buffer.iter().enumerate() {
        if *byte == b'\n' {
            return Some((index, 1));
        }
        if *byte == b'\r' {
            if index + 1 < buffer.len() {
                if buffer[index + 1] == b'\n' {
                    return Some((index, 2));
                }
                return Some((index, 1));
            }
            return None;
        }
    }
    None
}
