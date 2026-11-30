//! WireGuard 密钥：wg 的 base64 格式、UAPI 的 hex 格式、X25519 公钥推导。
//!
//! `wg genkey` 的语义是「32 个随机字节 + clamp」，而 `wg pubkey` 是拿这把私钥做
//! 一次 X25519 basepoint 乘法。这里不用 wg-tool，因为 Windows 包里不保证带它；
//! 两个格式（文件里 base64、UAPI 里 hex）都在这一层转换。

use std::fs;
use std::path::Path;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;

use crate::paths::Paths;

pub const KEY_LEN: usize = 32;

/// 生成服务端/客户端私钥。clamp 是 WireGuard 的规定：低位清零、高位清到 63 并
/// 置第 6 位，保证标量落在曲线子群上。x25519 每次运算也会 clamp，但先做一次让
/// 落盘的文件本身就是 wg 认可的形式（`wg genkey` 写出来的就是 clamp 过的）。
pub fn generate_private() -> Result<[u8; KEY_LEN], String> {
    let mut key = [0u8; KEY_LEN];
    getrandom::getrandom(&mut key).map_err(|e| format!("取随机数失败：{e}"))?;
    clamp(&mut key);
    Ok(key)
}

pub fn clamp(key: &mut [u8; KEY_LEN]) {
    key[0] &= 248;
    key[31] &= 127;
    key[31] |= 64;
}

/// 公钥 = X25519(私钥, basepoint)。x25519() 内部对标量再 clamp 一次，对已经
/// clamp 过的字节是幂等的，所以从磁盘上读回来的旧密钥也能得到 wg 认的公钥。
pub fn public_key(private: &[u8; KEY_LEN]) -> [u8; KEY_LEN] {
    x25519_dalek::x25519(*private, x25519_dalek::X25519_BASEPOINT_BYTES)
}

/// 文件里的 wg 格式：标准 base64，32 字节正好 44 个字符、末尾一个 `=`。
pub fn encode(key: &[u8; KEY_LEN]) -> String {
    STANDARD.encode(key)
}

pub fn decode(text: &str) -> Result<[u8; KEY_LEN], String> {
    let text = text.trim();
    let raw = STANDARD
        .decode(text)
        .map_err(|e| format!("不是合法的 base64 密钥：{e}"))?;
    raw.try_into().map_err(|raw: Vec<u8>| {
        format!("密钥长度不对（要 {KEY_LEN} 字节，实际 {} 字节）", raw.len())
    })
}

/// UAPI 的配置协议里密钥是 64 个十六进制字符，小写；WireGuard 官方实现也只
/// 接受小写，所以写入方向固定小写。
pub fn to_hex(key: &[u8; KEY_LEN]) -> String {
    let mut out = String::with_capacity(KEY_LEN * 2);
    for byte in key {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// 反方向只在测试里用：管子里的密钥永远是本进程写出去的。留在同一层是为了
/// 让 hex 转换的两个方向挨着，改格式时不会只改一半。
#[cfg(test)]
pub fn from_hex(text: &str) -> Result<[u8; KEY_LEN], String> {
    let text = text.trim();
    if text.len() != KEY_LEN * 2 {
        return Err(format!(
            "十六进制密钥长度不对（要 {} 个字符，实际 {} 个）",
            KEY_LEN * 2,
            text.len()
        ));
    }
    let mut key = [0u8; KEY_LEN];
    let bytes = text.as_bytes();
    for i in 0..KEY_LEN {
        let pair = std::str::from_utf8(&bytes[i * 2..i * 2 + 2])
            .map_err(|_| format!("十六进制密钥里有非 ASCII 字符：{text}"))?;
        key[i] = u8::from_str_radix(pair, 16)
            .map_err(|_| format!("十六进制密钥里有非法字符：{text}"))?;
    }
    Ok(key)
}

/// 生成（首次）或校正服务端密钥对；公钥每次从私钥重算，和 shell 版的
/// ensure_keys 一样，避免 server.pub 和服务端私钥对不上。
pub fn ensure_server_keys(paths: &Paths) -> Result<(), String> {
    paths.ensure_data_dir()?;
    let dir = paths.wg_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("建不了密钥目录 {}：{e}", dir.display()))?;

    let private = match read_key_file(&paths.server_key())? {
        Some(key) => key,
        None => {
            let key = generate_private()?;
            write_key_file(&paths.server_key(), &key)?;
            crate::log(&format!("首次启动：已生成服务端私钥 {}", paths.server_key().display()));
            key
        }
    };
    let public = public_key(&private);
    write_key_file(&paths.server_pub(), &public)?;
    Ok(())
}

/// 读文件里的 base64 私钥；文件不存在或只有空白时返回 None（= 还没生成），
/// 内容不是合法密钥时报错，而不是悄悄换一把新钥匙（那会让所有已有 peer 失联）。
pub fn read_key_file(path: &Path) -> Result<Option<[u8; KEY_LEN]>, String> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("读不了 {}：{e}", path.display())),
    };
    if text.trim().is_empty() {
        return Ok(None);
    }
    decode(&text)
        .map(Some)
        .map_err(|e| format!("{} 里的私钥不可用（{e}）", path.display()))
}

pub fn write_key_file(path: &Path, key: &[u8; KEY_LEN]) -> Result<(), String> {
    // wg genkey 的输出带一个换行，留着，别的工具按行读。
    fs::write(path, format!("{}\n", encode(key)))
        .map_err(|e| format!("写不了 {}：{e}", path.display()))
}

/// 服务端公钥的 base64 文本（给客户端配置用）；缺失时 None。
pub fn read_server_public(paths: &Paths) -> Result<Option<String>, String> {
    match fs::read_to_string(paths.server_pub()) {
        Ok(text) => {
            let text = text.trim().to_string();
            Ok(if text.is_empty() { None } else { Some(text) })
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("读不了 {}：{e}", paths.server_pub().display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 7748 6.1 的 Alice：私钥和它对应的公钥（也就是 `wg pubkey` 的输出）。
    const ALICE_PRIVATE: &str =
        "77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a";
    const ALICE_PUBLIC: &str =
        "8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a";

    #[test]
    fn clamp_clears_and_sets_the_required_bits() {
        let mut key = [0xffu8; KEY_LEN];
        clamp(&mut key);
        assert_eq!(key[0], 0xf8, "低三位必须清零");
        assert_eq!(key[31], 0x7f, "最高位必须清零");
        assert_eq!(key[31] & 0x40, 0x40, "第 6 位必须置一");

        let mut zeros = [0u8; KEY_LEN];
        clamp(&mut zeros);
        assert_eq!(zeros[0], 0);
        assert_eq!(zeros[31], 0x40);
    }

    #[test]
    fn public_key_matches_rfc7748_vector() {
        let private = from_hex(ALICE_PRIVATE).expect("测试向量应当是合法 hex");
        assert_eq!(to_hex(&public_key(&private)), ALICE_PUBLIC);
    }

    #[test]
    fn clamping_an_already_clamped_key_is_idempotent() {
        let mut key = [7u8; KEY_LEN];
        clamp(&mut key);
        let once = key;
        clamp(&mut key);
        assert_eq!(once, key);
        assert_eq!(public_key(&once), public_key(&key));
    }

    #[test]
    fn base64_round_trip_and_shape() {
        let key = [0xabu8; KEY_LEN];
        let text = encode(&key);
        assert_eq!(text.len(), 44);
        assert!(text.ends_with('='), "32 字节的标准 base64 末尾有一个 =");
        assert_eq!(decode(&text).unwrap(), key);
        assert_eq!(decode(&format!("  {text}\r\n")).unwrap(), key);
    }

    #[test]
    fn base64_rejects_wrong_length_and_garbage() {
        assert!(decode("AAAA").is_err());
        assert!(decode("not base64 at all!").is_err());
        let long = STANDARD.encode([0u8; 31]);
        let err = decode(&long).unwrap_err();
        assert!(err.contains("长度不对"), "{err}");
    }

    #[test]
    fn hex_round_trip_is_lowercase() {
        let key = from_hex(ALICE_PRIVATE).unwrap();
        assert_eq!(to_hex(&key), ALICE_PRIVATE);
        let upper = from_hex(&ALICE_PRIVATE.to_uppercase()).unwrap();
        assert_eq!(upper, key);
        assert_eq!(to_hex(&[0u8; KEY_LEN]), "0".repeat(KEY_LEN * 2));
    }

    #[test]
    fn hex_rejects_bad_input() {
        assert!(from_hex("abcd").unwrap_err().contains("长度不对"));
        let bad = "zz".repeat(KEY_LEN);
        assert!(from_hex(&bad).unwrap_err().contains("非法字符"));
    }

    #[test]
    fn generated_keys_are_clamped_and_have_public_counterparts() {
        let private = generate_private().unwrap();
        assert_eq!(private[0] & 0b111, 0);
        assert_eq!(private[31] & 0b1000_0000, 0);
        assert_ne!(private, [0u8; KEY_LEN], "随机字节不该全零");
        assert_eq!(public_key(&private), public_key(&private));
        assert_ne!(public_key(&private), private);
    }
}
