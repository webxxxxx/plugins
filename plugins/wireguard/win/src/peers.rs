//! data/peers.tsv：peer 列表。
//!
//! 和 shell 版同格式：一行一个 peer，制表符分隔
//! `id\tname\taddr\tpub\tpriv\tcreated`。名字里可以带空格，所以只能按 tab 切；
//! created 是 Unix 秒的字符串（页面按字符串显示，不用解析）。

use std::fs;
use std::path::Path;

use crate::paths::Paths;
use crate::settings::Settings;

pub const FIELD_COUNT: usize = 6;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peer {
    pub id: u64,
    pub name: String,
    pub addr: String,
    pub public_key: String,
    pub private_key: String,
    pub created: String,
}

/// 解析。id 不是数字的行直接丢掉：shell 版会把这种行的 id 原样拼进 JSON，
/// 拼出来就不是合法 JSON 了；这侧宁可少一个坏 peer，也不能让整页读不出来。
/// 字段不足的按空串补齐（shell 的 read 也这样），多余字段留进 created（和
/// `read` 把剩余字段塞给最后一个变量一致）。
pub fn parse(text: &str) -> Vec<Peer> {
    let mut peers = Vec::new();
    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        let id = match fields[0].trim().parse::<u64>() {
            Ok(id) => id,
            Err(_) => continue,
        };
        let field = |index: usize| -> String {
            if index == FIELD_COUNT - 1 && fields.len() > FIELD_COUNT {
                fields[index..].join("\t")
            } else {
                fields.get(index).copied().unwrap_or("").to_string()
            }
        };
        peers.push(Peer {
            id,
            name: field(1),
            addr: field(2),
            public_key: field(3),
            private_key: field(4),
            created: field(5),
        });
    }
    peers
}

pub fn serialize(peers: &[Peer]) -> String {
    let mut out = String::new();
    for peer in peers {
        // 制表符/换行会把一行撑成两行，写盘前换成空格；这只影响被手改坏的名字。
        let clean = |value: &str| value.replace(['\t', '\r', '\n'], " ");
        out.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\t{}\n",
            peer.id,
            clean(&peer.name),
            clean(&peer.addr),
            clean(&peer.public_key),
            clean(&peer.private_key),
            clean(&peer.created)
        ));
    }
    out
}

pub fn read(path: &Path) -> Result<Vec<Peer>, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(parse(&text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("读不了 peer 列表 {}：{e}", path.display())),
    }
}

/// 原子替换：临时文件 + rename，避免看守读到一个只有半行的列表。
pub fn write(path: &Path, peers: &[Peer]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("建不了 peer 列表目录 {}：{e}", parent.display()))?;
    }
    let tmp = path.with_extension("tsv.tmp");
    fs::write(&tmp, serialize(peers)).map_err(|e| format!("写不了 {}：{e}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("替换不了 {}：{e}", path.display())
    })
}

/// 只是确保文件存在（首次 add_peer 时用），内容不动。
pub fn ensure_file(path: &Path) -> Result<(), String> {
    if path.exists() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("建不了 peer 列表目录 {}：{e}", parent.display()))?;
    }
    fs::write(path, "").map_err(|e| format!("建不了 {}：{e}", path.display()))
}

/// 下一个 peer id = 现有最大 id + 1；空列表从 1 开始。
pub fn next_id(peers: &[Peer]) -> u64 {
    peers.iter().map(|peer| peer.id).max().unwrap_or(0) + 1
}

/// /24 里下一个可用地址：从 .2 起，避开服务端地址和已分配地址。返回完整地址。
pub fn next_host_addr(net: &str, server_addr: &str, peers: &[Peer]) -> Option<String> {
    let base = net.strip_suffix("/24")?;
    let octets = crate::settings::ipv4_octets(base)?;
    let mut used = vec![crate::settings::ipv4_octets(server_addr)?[3]];
    for peer in peers {
        if let Some(octets) = crate::settings::ipv4_octets(&peer.addr) {
            used.push(octets[3]);
        }
    }
    let host = (2u16..=254).find(|candidate| !used.contains(&(*candidate as u8)))?;
    Some(format!(
        "{}.{}.{}.{}",
        octets[0], octets[1], octets[2], host
    ))
}

/// 1.0 只有一套对端密钥（data/wg/peer.key + peer.pub）。首次启动把它迁进
/// peers.tsv，地址按当前网段重新分配；已经有 peer 时什么都不做。
pub fn migrate_legacy(paths: &Paths, settings: &Settings) -> Result<(), String> {
    let peers_path = paths.peers();
    if let Ok(text) = fs::read_to_string(&peers_path) {
        if !text.trim().is_empty() {
            return Ok(());
        }
    }
    let read_trimmed = |path: std::path::PathBuf| -> Option<String> {
        let text = fs::read_to_string(path).ok()?;
        let text = text.trim().to_string();
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
    };
    let Some(private) = read_trimmed(paths.wg_dir().join("peer.key")) else {
        return Ok(());
    };
    let Some(public) = read_trimmed(paths.wg_dir().join("peer.pub")) else {
        return Ok(());
    };
    let Some(addr) = next_host_addr(&settings.net, &settings.addr, &[]) else {
        return Ok(());
    };
    let peer = Peer {
        id: 1,
        name: "旧客户端".to_string(),
        addr: addr.clone(),
        public_key: public,
        private_key: private,
        created: crate::unix_now().to_string(),
    };
    write(&peers_path, &[peer])?;
    crate::log(&format!(
        "迁移 1.0 的对端密钥到 {}（地址 {addr}）",
        peers_path.display()
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peer(id: u64, addr: &str) -> Peer {
        Peer {
            id,
            name: format!("peer-{id}"),
            addr: addr.to_string(),
            public_key: format!("pub-{id}"),
            private_key: format!("priv-{id}"),
            created: "1700000000".to_string(),
        }
    }

    #[test]
    fn parse_and_serialize_round_trip() {
        let text = "1\t手机\t10.99.0.2\tAAAA\tBBBB\t1700000000\n\
                    2\t客厅 电视\t10.99.0.3\tCCCC\tDDDD\t1700000001\n";
        let peers = parse(text);
        assert_eq!(peers.len(), 2);
        assert_eq!(
            peers[0],
            Peer {
                id: 1,
                name: "手机".to_string(),
                addr: "10.99.0.2".to_string(),
                public_key: "AAAA".to_string(),
                private_key: "BBBB".to_string(),
                created: "1700000000".to_string(),
            }
        );
        assert_eq!(peers[1].name, "客厅 电视");
        assert_eq!(serialize(&peers), text);
    }

    #[test]
    fn parse_skips_bad_ids_and_fills_missing_fields() {
        let text = "\n\
                    not-a-number\tx\t10.99.0.9\tp\tq\t1\n\
                    7\t只有名字\n\
                    \n";
        let peers = parse(text);
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].id, 7);
        assert_eq!(peers[0].name, "只有名字");
        assert_eq!(peers[0].addr, "");
        assert_eq!(peers[0].public_key, "");
        assert_eq!(peers[0].created, "");
    }

    #[test]
    fn parse_handles_crlf_and_extra_columns() {
        let text = "3\tname\t10.99.0.4\tpub\tpriv\t1700000000\textra\r\n";
        let peers = parse(text);
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].created, "1700000000\textra");
    }

    #[test]
    fn next_id_is_max_plus_one() {
        assert_eq!(next_id(&[]), 1);
        assert_eq!(next_id(&[peer(3, "10.99.0.2")]), 4);
        assert_eq!(
            next_id(&[peer(3, "10.99.0.2"), peer(9, "10.99.0.5")]),
            10
        );
    }

    #[test]
    fn next_addr_starts_at_two_and_avoids_used_hosts() {
        assert_eq!(
            next_host_addr("10.99.0.0/24", "10.99.0.1", &[]),
            Some("10.99.0.2".to_string())
        );
        let peers = vec![peer(1, "10.99.0.2"), peer(2, "10.99.0.3")];
        assert_eq!(
            next_host_addr("10.99.0.0/24", "10.99.0.1", &peers),
            Some("10.99.0.4".to_string())
        );
    }

    #[test]
    fn next_addr_skips_a_server_address_that_is_not_one() {
        let peers = vec![peer(1, "10.99.0.2")];
        assert_eq!(
            next_host_addr("10.99.0.0/24", "10.99.0.50", &peers),
            Some("10.99.0.3".to_string())
        );
    }

    #[test]
    fn next_addr_gives_up_when_the_slash_24_is_full() {
        let peers: Vec<Peer> = (2..=254)
            .map(|last| peer(last as u64, &format!("10.99.0.{last}")))
            .collect();
        assert_eq!(next_host_addr("10.99.0.0/24", "10.99.0.1", &peers), None);
    }

    #[test]
    fn next_addr_refuses_non_slash_24_networks() {
        assert_eq!(next_host_addr("10.99.0.0/16", "10.99.0.1", &[]), None);
        assert_eq!(next_host_addr("10.99.0.0", "10.99.0.1", &[]), None);
    }
}
