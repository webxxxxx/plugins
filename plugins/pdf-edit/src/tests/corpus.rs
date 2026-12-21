//! 票 10 合成语料 fixture：6 类 PDF 全部用代码生成，不引入二进制资产。
//!
//! - `write_text_pdf`：纯文字层（多行 + 一条长行）
//! - `write_form_pdf`：`/AcroForm` 三个字段（`/FT /Tx`、`/FT /Btn`、`/FT /Ch`），
//!   每个字段既是 Field 又是 Widget 注释、都带 `/Rect`，`/AcroForm /Fields` 登记它们
//! - `write_image_pdf`：页面上的位图 Image XObject（8x8 原始 RGB，FlateDecode）+ 一行文字
//! - `write_subset_font_pdf`：嵌入 TrueType 字体（`/FontFile2` + `/Widths` + `/ToUnicode`）
//! - `write_narrow_subset_font_pdf`：窄子集字体（Differences 只登记 9 个字形、无 `/ToUnicode`）
//! - `write_cjk_mapped_font_pdf`：靠自定义 `/ToUnicode` 编得出 CJK 码位的字体
//! - `write_scanned_pdf`：整页一张图、**没有文字层**
//! - `write_encrypted_pdf`：standard security handler 加密（空用户密码，/P 不含「可修改」位）
//! - `write_encrypted_modifiable_pdf`：同上但 /P 含「可修改」位（仍是加密文件）
//! - `write_encrypted_password_pdf`：同上但用户密码非空（空密码打不开 → 需要密码）
//!
//! 全部 `pub(crate)`，供 `acceptance.rs` 与后续票的测试复用。

use lopdf::content::{Content, Operation};
use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream};
use std::path::Path;

const PAGE_W: i64 = 612;
const PAGE_H: i64 = 792;

// ---------- 内部骨架 ----------

fn helvetica(doc: &mut Document) -> ObjectId {
    doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
    })
}

/// 加一页（单页文档）并装好 `/Pages` 与 `/Catalog`；返回 (page_id, catalog_id)。
fn add_page(
    doc: &mut Document,
    pages_id: ObjectId,
    operations: Vec<Operation>,
    resources: Dictionary,
) -> (ObjectId, ObjectId) {
    let content = Content { operations };
    let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
    let resources_id = doc.add_object(Object::Dictionary(resources));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "Contents" => content_id,
        "Resources" => resources_id,
        "MediaBox" => vec![0.into(), 0.into(), PAGE_W.into(), PAGE_H.into()],
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1,
        }),
    );
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    (page_id, catalog_id)
}

fn show_text(text: &str) -> Operation {
    Operation::new("Tj", vec![Object::string_literal(text)])
}

/// 8x8 原始 RGB 位图（192 字节）：压缩后体积明显变小，所以流会带上 `/Filter /FlateDecode`。
fn rgb_8x8() -> Vec<u8> {
    let mut data = Vec::with_capacity(8 * 8 * 3);
    for y in 0..8u8 {
        for x in 0..8u8 {
            data.push(x * 32);
            data.push(y * 32);
            data.push(255 - x * 32);
        }
    }
    data
}

/// 一个 8x8 FlateDecode 的 Image XObject。
fn image_xobject(doc: &mut Document) -> ObjectId {
    let mut stream = Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => 8,
            "Height" => 8,
            "ColorSpace" => "DeviceRGB",
            "BitsPerComponent" => 8,
        },
        rgb_8x8(),
    );
    stream.compress().expect("compress image stream");
    assert!(
        stream.dict.get(b"Filter").is_ok(),
        "8x8 位图应被压缩成 /Filter /FlateDecode"
    );
    doc.add_object(stream)
}

// ---------- 1. 文字层 ----------

/// 纯文字层：三行（每行一个独立 BT/ET 块，含一条 68 字符的长行）。
/// 独立块让 `extract_text` 按行输出，便于做「只有被改的那一行不同」的比对。
pub(crate) fn write_text_pdf(path: &Path) {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = helvetica(&mut doc);
    let resources = dictionary! { "Font" => dictionary! { "F1" => font_id } };
    let mut ops = Vec::new();
    for (i, (text, size)) in [
        ("Hello world", 12),
        ("A second line", 12),
        (
            "The quick brown fox jumps over the lazy dog and keeps on running far away",
            10,
        ),
    ]
    .iter()
    .enumerate()
    {
        let y = 720 - 28 * i as i64;
        ops.extend([
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), (*size as i64).into()]),
            Operation::new("Td", vec![72.into(), y.into()]),
            show_text(text),
            Operation::new("ET", vec![]),
        ]);
    }
    add_page(&mut doc, pages_id, ops, resources);
    doc.save(path).expect("save text pdf");
}

// ---------- 2. 表单 ----------

/// 带 `/AcroForm` 的 1 页 PDF：文本字段 + 勾选框 + 下拉，各有 Widget 注释与 `/Rect`。
pub(crate) fn write_form_pdf(path: &Path) {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = helvetica(&mut doc);
    let resources = dictionary! {
        "Font" => dictionary! { "F1" => font_id, "Helv" => font_id },
    };
    let ops = vec![
        Operation::new("BT", vec![]),
        Operation::new("Tf", vec!["F1".into(), 12.into()]),
        Operation::new("Td", vec![72.into(), 720.into()]),
        show_text("Form page"),
        Operation::new("ET", vec![]),
    ];
    let (page_id, catalog_id) = add_page(&mut doc, pages_id, ops, resources);

    // Field + Widget 合一的注释对象（PDF 允许一个对象既是字段又是它的外观注释）。
    let tx_id = doc.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Widget",
        "FT" => "Tx",
        "T" => Object::string_literal("name"),
        "TU" => Object::string_literal("Your name"),
        "V" => Object::string_literal("Alice"),
        "DA" => Object::string_literal("/Helv 12 Tf 0 g"),
        "Rect" => vec![72.into(), 640.into(), 300.into(), 664.into()],
        "P" => page_id,
    });
    let btn_id = doc.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Widget",
        "FT" => "Btn",
        "T" => Object::string_literal("agree"),
        "V" => "Off",
        "AS" => "Off",
        "Rect" => vec![72.into(), 600.into(), 96.into(), 624.into()],
        "P" => page_id,
    });
    let ch_id = doc.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Widget",
        "FT" => "Ch",
        "T" => Object::string_literal("plan"),
        "Opt" => vec![Object::string_literal("Free"), Object::string_literal("Pro")],
        "V" => Object::string_literal("Pro"),
        "DA" => Object::string_literal("/Helv 12 Tf 0 g"),
        "Rect" => vec![72.into(), 560.into(), 200.into(), 584.into()],
        "P" => page_id,
    });

    let acro_id = doc.add_object(dictionary! {
        "Fields" => vec![tx_id.into(), btn_id.into(), ch_id.into()],
        "NeedAppearances" => true,
        "DA" => Object::string_literal("/Helv 0 Tf 0 g"),
        "DR" => dictionary! { "Font" => dictionary! { "Helv" => font_id } },
    });

    if let Some(Object::Dictionary(page)) = doc.objects.get_mut(&page_id) {
        page.set("Annots", vec![tx_id.into(), btn_id.into(), ch_id.into()]);
    }
    if let Some(Object::Dictionary(catalog)) = doc.objects.get_mut(&catalog_id) {
        catalog.set("AcroForm", acro_id);
    }
    doc.save(path).expect("save form pdf");
}

// ---------- 3. 图片 ----------

/// 页面上一张 8x8 位图 + 一行文字（有文字层，可编辑）。
pub(crate) fn write_image_pdf(path: &Path) {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = helvetica(&mut doc);
    let img_id = image_xobject(&mut doc);
    let resources = dictionary! {
        "Font" => dictionary! { "F1" => font_id },
        "XObject" => dictionary! { "Im1" => img_id },
    };
    let ops = vec![
        Operation::new("q", vec![]),
        Operation::new(
            "cm",
            vec![
                100.into(),
                0.into(),
                0.into(),
                100.into(),
                72.into(),
                500.into(),
            ],
        ),
        Operation::new("Do", vec!["Im1".into()]),
        Operation::new("Q", vec![]),
        Operation::new("BT", vec![]),
        Operation::new("Tf", vec!["F1".into(), 12.into()]),
        Operation::new("Td", vec![72.into(), 720.into()]),
        show_text("Image page"),
        Operation::new("ET", vec![]),
    ];
    add_page(&mut doc, pages_id, ops, resources);
    doc.save(path).expect("save image pdf");
}

// ---------- 4. 子集字体 ----------

/// 1 字节 WinAnsi 码位到 UCS-2 的 ToUnicode CMap（0x20–0x7E 原样映射）。
const TO_UNICODE_CMAP: &str = "\
/CIDInit /ProcSet findresource begin
12 dict begin
begincmap
/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def
/CMapName /Adobe-Identity-UCS def
/CMapType 2 def
1 begincodespacerange
<00> <FF>
endcodespacerange
1 beginbfrange
<20> <7E> <0020>
endbfrange
endcmap
CMapName currentdict /CMap defineresource pop
end
end
";

/// 找一份可用的系统 TrueType（允许运行期从 `C:\Windows\Fonts` 读，读不到就跳过该 fixture）。
fn system_font() -> Option<Vec<u8>> {
    let dir = Path::new("C:\\Windows\\Fonts");
    for name in [
        "arial.ttf",
        "segoeui.ttf",
        "verdana.ttf",
        "calibri.ttf",
        "cour.ttf",
        "times.ttf",
    ] {
        if let Ok(bytes) = std::fs::read(dir.join(name)) {
            if !bytes.is_empty() {
                return Some(bytes);
            }
        }
    }
    None
}

/// ASCII 0x20–0x7E 的宽度（1/1000 em，来自真实字形的 advance width）；缺字形时退回 500。
fn ascii_widths(data: &[u8]) -> Option<Vec<Object>> {
    let face = ttf_parser::Face::parse(data, 0).ok()?;
    let upem = face.units_per_em() as f64;
    let mut widths = Vec::with_capacity(95);
    for ch in 32u8..=126u8 {
        let w = face
            .glyph_index(ch as char)
            .and_then(|gid| face.glyph_hor_advance(gid))
            .map(|adv| (adv as f64 * 1000.0 / upem).round() as i64)
            .unwrap_or(500);
        widths.push(Object::Integer(w));
    }
    Some(widths)
}

/// 嵌入了真实 TrueType 字体的 1 页 PDF：`/FontFile2` + `/Widths`（与字形一致）+ `/ToUnicode`。
///
/// 读不到系统字体时打一行 eprintln 并返回 `false`（测试据此跳过断言，不硬失败）。
pub(crate) fn write_subset_font_pdf(path: &Path) -> bool {
    let Some(data) = system_font() else {
        eprintln!("skip subset-font fixture: 读不到系统 TrueType（C:\\Windows\\Fonts）");
        return false;
    };
    let Some(widths) = ascii_widths(&data) else {
        eprintln!("skip subset-font fixture: 字体无法被 ttf-parser 解析");
        return false;
    };

    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let descriptor_id = embedded_descriptor(&mut doc, &data);
    let to_unicode_id = doc.add_object(Stream::new(
        dictionary! {},
        TO_UNICODE_CMAP.as_bytes().to_vec(),
    ));
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "TrueType",
        "BaseFont" => "AAAAAA+Arial",
        "FirstChar" => 32,
        "LastChar" => 126,
        "Widths" => widths,
        "Encoding" => "WinAnsiEncoding",
        "FontDescriptor" => descriptor_id,
        "ToUnicode" => to_unicode_id,
    });

    let resources = dictionary! { "Font" => dictionary! { "F1" => font_id } };
    let ops = vec![
        Operation::new("BT", vec![]),
        Operation::new("Tf", vec!["F1".into(), 12.into()]),
        Operation::new("Td", vec![72.into(), 720.into()]),
        show_text("Embedded subset font"),
        Operation::new("ET", vec![]),
    ];
    add_page(&mut doc, pages_id, ops, resources);
    doc.save(path).expect("save subset-font pdf");
    true
}

/// `/FontFile2` + `/FontDescriptor`：嵌一份真实 TrueType（流不压缩，`/Length1` 是未压缩长度）。
/// 调用方负责先把字体字节读出来（读不到就早退，别生成半成品 fixture）。
fn embedded_descriptor(doc: &mut Document, data: &[u8]) -> ObjectId {
    let font_file_id = doc.add_object(
        Stream::new(
            dictionary! { "Length1" => data.len() as i64 },
            data.to_vec(),
        )
        .with_compression(false),
    );
    doc.add_object(dictionary! {
        "Type" => "FontDescriptor",
        "FontName" => "AAAAAA+Arial",
        "Flags" => 32,
        "FontBBox" => vec![(-665).into(), (-325).into(), 2000.into(), 1040.into()],
        "ItalicAngle" => 0,
        "Ascent" => 905,
        "Descent" => -212,
        "CapHeight" => 716,
        "StemV" => 80,
        "FontFile2" => font_file_id,
    })
}

/// 窄子集字体（票 06 缺字报错用的 fixture）：真子集字体长这样 —— `/Encoding` 是自建的
/// `/Differences`（只登记用到的 9 个字形，码 1..9），`/Widths` 只覆盖这些码，`/FontFile2`
/// 嵌真字体。**故意不挂 `/ToUnicode`**，这样 lopdf 解析出的 `Encoding` 落在 `Differences`
/// 分支（挂了 ToUnicode 会走 `UnicodeMapEncoding`，那一支由 `write_subset_font_pdf` 覆盖）。
///
/// 码位表：1=/s 2=/u 3=/b 4=/e 5=/t 6=/space 7=/f 8=/o 9=/n
/// → 页面上那一行是 `subset font test`（码 `[1,2,3,1,4,5,6,7,8,9,5,6,5,4,1,5]`）。
///
/// 读不到系统字体时返回 `false`（测试据此跳过）。
pub(crate) fn write_narrow_subset_font_pdf(path: &Path) -> bool {
    let Some(data) = system_font() else {
        eprintln!("skip narrow-subset fixture: 读不到系统 TrueType（C:\\Windows\\Fonts）");
        return false;
    };

    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let descriptor_id = embedded_descriptor(&mut doc, &data);
    // 码 1..9 的字形名（顺序 = 码位顺序）。
    let glyphs = ["s", "u", "b", "e", "t", "space", "f", "o", "n"];
    let mut differences: Vec<Object> = vec![1i64.into()];
    differences.extend(
        glyphs
            .iter()
            .map(|name| Object::Name(name.as_bytes().to_vec())),
    );
    let widths: Vec<Object> = vec![Object::Integer(500); glyphs.len()];
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "TrueType",
        "BaseFont" => "AAAAAA+Arial",
        "FirstChar" => 1,
        "LastChar" => glyphs.len() as i64,
        "Widths" => widths,
        "Encoding" => dictionary! { "Type" => "Encoding", "Differences" => differences },
        "FontDescriptor" => descriptor_id,
    });

    let line: Vec<u8> = vec![1, 2, 3, 1, 4, 5, 6, 7, 8, 9, 5, 6, 5, 4, 1, 5];
    let resources = dictionary! { "Font" => dictionary! { "F1" => font_id } };
    let ops = vec![
        Operation::new("BT", vec![]),
        Operation::new("Tf", vec!["F1".into(), 12.into()]),
        Operation::new("Td", vec![72.into(), 720.into()]),
        Operation::new(
            "Tj",
            vec![Object::String(line, lopdf::StringFormat::Hexadecimal)],
        ),
        Operation::new("ET", vec![]),
    ];
    add_page(&mut doc, pages_id, ops, resources);
    doc.save(path).expect("save narrow-subset pdf");
    true
}

/// 能编 CJK 码位的字体（票 06 的 CJK 断行测试用）：`/BaseFont /AAAAAA+SimSun`、`/Widths`
/// 只给码 1/2（因此 CJK 码位量宽度时走 500/1000 em 的兜底），`/ToUnicode` 把码 1 映到
/// `世`、码 2 映到 `界`。没有 `/Encoding`（基编码 StandardEncoding）—— 简单字体只有靠自定义
/// ToUnicode 才编得出 CJK 码位，这也正是真实 CJK 子集字体的样子。
///
/// 页面上那一行是 `世界世界世界`（码 `[1,2,1,2,1,2]`）。不依赖系统字体，永远生成得出来。
pub(crate) fn write_cjk_mapped_font_pdf(path: &Path) {
    const CJK_CMAP: &str = "\
/CIDInit /ProcSet findresource begin
12 dict begin
begincmap
/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def
/CMapName /Adobe-Identity-UCS def
/CMapType 2 def
1 begincodespacerange
<00> <FF>
endcodespacerange
2 beginbfchar
<01> <4E16>
<02> <754C>
endbfchar
endcmap
CMapName currentdict /CMap defineresource pop
end
end
";

    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let to_unicode_id = doc.add_object(Stream::new(dictionary! {}, CJK_CMAP.as_bytes().to_vec()));
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "TrueType",
        "BaseFont" => "AAAAAA+SimSun",
        "FirstChar" => 1,
        "LastChar" => 2,
        "Widths" => vec![Object::Integer(500), Object::Integer(500)],
        "ToUnicode" => to_unicode_id,
    });

    let resources = dictionary! { "Font" => dictionary! { "F1" => font_id } };
    let ops = vec![
        Operation::new("BT", vec![]),
        Operation::new("Tf", vec!["F1".into(), 12.into()]),
        Operation::new("Td", vec![72.into(), 720.into()]),
        Operation::new(
            "Tj",
            vec![Object::String(
                vec![1, 2, 1, 2, 1, 2],
                lopdf::StringFormat::Hexadecimal,
            )],
        ),
        Operation::new("ET", vec![]),
    ];
    add_page(&mut doc, pages_id, ops, resources);
    doc.save(path).expect("save cjk-mapped pdf");
}

// ---------- 5. 扫描件 ----------

/// 整页一张图、**没有文字层**（没有任何字体资源，也没有文字操作）。
pub(crate) fn write_scanned_pdf(path: &Path) {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let img_id = image_xobject(&mut doc);
    let resources = dictionary! { "XObject" => dictionary! { "Im0" => img_id } };
    let ops = vec![
        Operation::new("q", vec![]),
        Operation::new(
            "cm",
            vec![
                PAGE_W.into(),
                0.into(),
                0.into(),
                PAGE_H.into(),
                0.into(),
                0.into(),
            ],
        ),
        Operation::new("Do", vec!["Im0".into()]),
        Operation::new("Q", vec![]),
    ];
    add_page(&mut doc, pages_id, ops, resources);
    doc.save(path).expect("save scanned pdf");
}

// ---------- 5b. 旋转页 ----------

/// 带 `/Rotate` 的 1 页 1 行 PDF（MediaBox 612×792）。`page_rotate` 写在页上、`parent_rotate`
/// 写在 `/Pages` 上 —— `/Rotate` 是可继承属性，两种写法都该被认出来。
pub(crate) fn write_rotate_pdf(path: &Path, page_rotate: Option<i64>, parent_rotate: Option<i64>) {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = helvetica(&mut doc);
    let resources = dictionary! { "Font" => dictionary! { "F1" => font_id } };
    let ops = vec![
        Operation::new("BT", vec![]),
        Operation::new("Tf", vec!["F1".into(), 12.into()]),
        Operation::new("Td", vec![72.into(), 720.into()]),
        show_text("Rot"),
        Operation::new("ET", vec![]),
    ];
    let content_id = doc.add_object(Stream::new(
        dictionary! {},
        Content { operations: ops }.encode().unwrap(),
    ));
    let mut page = dictionary! {
        "Type" => "Page", "Parent" => pages_id, "Contents" => content_id,
        "Resources" => resources,
        "MediaBox" => vec![0.into(), 0.into(), PAGE_W.into(), PAGE_H.into()],
    };
    if let Some(rotate) = page_rotate {
        page.set("Rotate", rotate);
    }
    let page_id = doc.add_object(page);
    let mut pages = dictionary! { "Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1 };
    if let Some(rotate) = parent_rotate {
        pages.set("Rotate", rotate);
    }
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    doc.save(path).expect("save rotate pdf");
}

// ---------- 6. 加密 ----------
/// standard security handler 加密的 1 页 PDF（RC4-128，空用户密码，owner 密码 "owner"）。
/// `/P` 只有 `PRINTABLE | COPYABLE`：不含「modify contents」位（P & 8 = 0）→ 权限禁止修改。
pub(crate) fn write_encrypted_pdf(path: &Path) {
    use lopdf::encryption::Permissions;
    write_encrypted_pdf_with(path, "", Permissions::PRINTABLE | Permissions::COPYABLE);
}

/// `/P` 允许修改（含 modify contents 位），但空用户密码、owner 密码 "owner"。
/// 空密码就能解开 → 文件仍是加密的（本插件不做解密后写回）。
pub(crate) fn write_encrypted_modifiable_pdf(path: &Path) {
    use lopdf::encryption::Permissions;
    write_encrypted_pdf_with(path, "", Permissions::all());
}

/// 用户密码非空（"secret"，owner 密码 "owner"）、/P 全开：空密码打不开 → 需要密码。
pub(crate) fn write_encrypted_password_pdf(path: &Path) {
    use lopdf::encryption::Permissions;
    write_encrypted_pdf_with(path, "secret", Permissions::all());
}

fn write_encrypted_pdf_with(
    path: &Path,
    user_password: &str,
    permissions: lopdf::encryption::Permissions,
) {
    use lopdf::encryption::{EncryptionState, EncryptionVersion};

    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = helvetica(&mut doc);
    let resources = dictionary! { "Font" => dictionary! { "F1" => font_id } };
    let ops = vec![
        Operation::new("BT", vec![]),
        Operation::new("Tf", vec!["F1".into(), 12.into()]),
        Operation::new("Td", vec![72.into(), 720.into()]),
        show_text("Encrypted page"),
        Operation::new("ET", vec![]),
    ];
    add_page(&mut doc, pages_id, ops, resources);

    // 加密要求 trailer 带 /ID（两个 16 字节的十六进制串）。
    let file_id = Object::String(vec![0x5a; 16], lopdf::StringFormat::Hexadecimal);
    doc.trailer.set("ID", vec![file_id.clone(), file_id]);

    let state = EncryptionState::try_from(EncryptionVersion::V2 {
        document: &doc,
        owner_password: "owner",
        user_password,
        key_length: 128,
        permissions,
    })
    .expect("build encryption state");
    doc.encrypt(&state).expect("encrypt document");
    doc.save(path).expect("save encrypted pdf");
}
