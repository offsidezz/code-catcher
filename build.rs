//! Сжимает интерфейс и переводчик внутрь программы, добавляет значок.

use std::io::Write;
use std::path::Path;
use std::{env, fs};

fn main() {
    let out = env::var("OUT_DIR").unwrap();
    let mut table = String::from("pub const FILES: &[(&str, &[u8])] = &[\n");
    for folder in ["", "translator/", "lang/"] {
        let source = Path::new("ui").join(folder);
        println!("cargo:rerun-if-changed={}", source.display());
        let mut names: Vec<String> = fs::read_dir(&source)
            .unwrap()
            .filter_map(|e| e.unwrap().file_name().into_string().ok())
            .filter(|n| [".html", ".css", ".js", ".wasm", ".json"].iter().any(|end| n.ends_with(end)))
            .collect();
        names.sort();
        for name in names {
            println!("cargo:rerun-if-changed=ui/{folder}{name}");
            let packed = Path::new(&out).join(format!("{name}.z"));
            let mut encoder = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
            encoder.write_all(&fs::read(source.join(&name)).unwrap()).unwrap();
            fs::write(&packed, encoder.finish().unwrap()).unwrap();
            table += &format!("    (\"/{folder}{name}\", include_bytes!({packed:?})),\n");
        }
    }
    fs::write(Path::new(&out).join("files.rs"), table + "];\n").unwrap();

    println!("cargo:rerun-if-env-changed=CODECATCHER_REPO");
    println!("cargo:rerun-if-changed=assets");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    winresource::WindowsResource::new()
        .set_icon("assets/icon.ico")
        .set_manifest_file("assets/app.manifest")
        .set("ProductName", "Ловец кодов")
        .set("FileDescription", "Ловец кодов")
        .set("OriginalFilename", "Ловец кодов.exe")
        .compile()
        .unwrap();
}
