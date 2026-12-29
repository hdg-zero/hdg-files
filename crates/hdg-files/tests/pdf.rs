//! Lecture d'un PDF par le vrai programme, dans son processus.

use std::fmt::Write;
use std::path::{Path, PathBuf};

use hdg_files_core::pdf::Document;

/// PDF d'une page par dimension, remplie de rouge. `extra` complète la fin du document.
fn pdf(pages: &[(u32, u32)], extra: &str) -> String {
    let mut objects = vec!["<</Type/Catalog/Pages 2 0 R>>".to_owned()];
    let kids: String = (0..pages.len()).map(|i| format!("{} 0 R ", 3 + 2 * i)).collect();
    objects.push(format!("<</Type/Pages/Count {}/Kids[{kids}]>>", pages.len()));
    for (i, (width, height)) in pages.iter().enumerate() {
        objects.push(format!(
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 {width} {height}]/Contents {} 0 R>>",
            4 + 2 * i
        ));
        let content = format!("1 0 0 rg 0 0 {width} {height} re f");
        objects.push(format!("<</Length {}>>stream\n{content}\nendstream", content.len()));
    }
    let mut text = String::from("%PDF-1.4\n");
    let mut table = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for (i, object) in objects.iter().enumerate() {
        writeln!(table, "{:010} 00000 n ", text.len()).unwrap();
        writeln!(text, "{} 0 obj{object} endobj", i + 1).unwrap();
    }
    let (size, start) = (objects.len() + 1, text.len());
    write!(text, "{table}trailer<</Size {size}/Root 1 0 R{extra}>>\nstartxref\n{start}\n%%EOF\n")
        .unwrap();
    text
}

fn open(path: &Path) -> Result<Document, String> {
    let program = PathBuf::from(env!("CARGO_BIN_EXE_hdg-files"));
    Document::open_with(&program, path).map_err(|e| e.to_string())
}

#[test]
fn draws_pages_in_any_order() {
    let tmp = tempfile::tempdir().unwrap();
    // Un nom qui ressemble à une option, et des espaces.
    let path = tmp.path().join("--pdf-worker é.pdf");
    std::fs::write(&path, pdf(&[(600, 800), (800, 600)], "")).unwrap();
    let mut document = open(&path).unwrap();
    assert_eq!(document.pages(), [(600.0, 800.0), (800.0, 600.0)]);
    for (page, size) in [(1, (400, 300)), (0, (400, 533)), (1, (400, 300))] {
        let image = document.render(page, 400).unwrap();
        assert_eq!(image.dimensions(), size);
        assert_eq!(image.get_pixel(200, 150).0, [255, 0, 0, 255]);
    }
    assert!(document.render(2, 400).is_err());
    assert_eq!(document.thumbnail(256).unwrap().dimensions(), (192, 256));
}

#[test]
fn says_why_a_document_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("a.pdf");
    std::fs::write(&path, "pas un PDF").unwrap();
    assert_eq!(open(&path).err().unwrap(), "PDF illisible");
    let locked = "/ID[<00><00>]/Encrypt<</Filter/Standard/V 1/R 2/P -4/O<00>/U<00>>>";
    std::fs::write(&path, pdf(&[(600, 800)], locked)).unwrap();
    assert_eq!(open(&path).err().unwrap(), "PDF protégé par un mot de passe");
    // Un tube bloquerait le lecteur.
    let pipe = tmp.path().join("tube.pdf");
    std::process::Command::new("mkfifo").arg(&pipe).status().unwrap();
    assert!(open(&pipe).is_err());
}
