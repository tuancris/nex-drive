//! Writes the web page a phone would show: `page <document> <output folder>`.
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let d = nex_docs::load(a[1].as_ref(), nex_docs::encoded).unwrap();
    for (i, (_, h)) in nex_docs::html::render(&d, "Only the beginning is shown").into_iter().enumerate() {
        std::fs::write(format!("{}/{i}.html", a[2]), h).unwrap();
    }
}
