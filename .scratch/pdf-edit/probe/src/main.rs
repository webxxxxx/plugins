// Probe: what happens when pdf_oxide edits text on a loaded page?
//
// Step 1: build a small PDF with lopdf (one line of text).
// Step 2: open it with pdf_oxide, get page 0, find the text, set_text to a
//         much longer string, save the page, save the doc.
// Step 3: re-open with lopdf and check what happened to the content stream /
//         extracted text (does the original string survive? does the new one
//         appear? is there any reflow?).
fn main() {
    use pdf_oxide::editor::EditableDocument;
    let path = std::env::temp_dir().join("pdf-edit-probe-input.pdf");
    let out = std::env::temp_dir().join("pdf-edit-probe-out.pdf");

    make_pdf(&path).expect("make_pdf");
    println!("input written: {}", path.display());

    let mut editor = pdf_oxide::editor::DocumentEditor::open(&path).expect("open with pdf_oxide");
    let mut page = editor.get_page(0).expect("get_page(0)");

    let texts = page.find_text_containing("Hello");
    println!("pdf_oxide: found {} text element(s)", texts.len());
    for t in &texts {
        println!("  text={:?} font={} size={} bbox={:?}", t.text(), t.font_name(), t.font_size(), t.bbox());
    }
    assert!(!texts.is_empty(), "no text found");

    // change the text to something much longer
    let new_text = "Hello World This Is A Much Longer Line Of Text";
    page.set_text(texts[0].id(), new_text).expect("set_text");
    editor.save_page(page).expect("save_page");
    editor.save(&out).expect("save");
    println!("out written: {}", out.display());

    // now inspect the output PDF
    let doc = lopdf::Document::load(&out).expect("lopdf load output");
    let pages = doc.get_pages();
    println!("\n--- output PDF via lopdf ---");
    println!("pages: {}", pages.len());
    for (num, id) in pages {
        let content = doc.get_page_content(id);
        let s = String::from_utf8_lossy(&content);
        println!("page {num}: content stream len={}", content.len());
        println!("  contains 'Hello World'? {}", s.contains("Hello World"));
        println!("  contains 'Much Longer'? {}", s.contains("Much Longer"));
        let ex: String = s.chars().take(800).collect();
        println!("  excerpt: {ex:?}");
    }

    let extracted = doc.extract_text(&[1]).unwrap_or_default();
    println!("\nextract_text: {:?}", extracted);
}

fn make_pdf(path: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    use lopdf::{dictionary, content::{Content, Operation}, Document, Object, Stream};

    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
    });
    let resources_id = doc.add_object(dictionary! {
        "Font" => dictionary! { "F1" => font_id },
    });
    let content = Content {
        operations: vec![
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 12.into()]),
            Operation::new("Td", vec![72.into(), 720.into()]),
            Operation::new("Tj", vec![Object::string_literal("Hello")]),
            Operation::new("ET", vec![]),
        ],
    };
    let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode()?));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "Contents" => content_id,
        "Resources" => resources_id,
        "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
    });
    let pages = dictionary! {
        "Type" => "Pages",
        "Kids" => vec![page_id.into()],
        "Count" => 1,
    };
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    doc.save(path)?;
    Ok(())
}
