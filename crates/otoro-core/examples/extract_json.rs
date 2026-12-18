//! Prints the extracted facts of each file given on the command line as one JSON object.
fn main() {
    let mut out = serde_json::Map::new();
    for path in std::env::args().skip(1) {
        let text = std::fs::read_to_string(&path).unwrap();
        let facts = otoro_core::analyzer::extract::extract_file(&path, &text);
        out.insert(path, serde_json::to_value(&facts).unwrap());
    }
    println!("{}", serde_json::to_string(&serde_json::Value::Object(out)).unwrap());
}
