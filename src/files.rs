//! Интерфейс, переводы и переводчик, сжатые внутрь программы.

use std::io::Read;

include!(concat!(env!("OUT_DIR"), "/files.rs"));

pub fn get(name: &str) -> Option<Vec<u8>> {
    let (_, packed) = FILES.iter().find(|(file, _)| *file == name)?;
    let mut data = Vec::new();
    flate2::read::DeflateDecoder::new(*packed).read_to_end(&mut data).ok()?;
    Some(data)
}
