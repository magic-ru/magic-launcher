use image::{codecs::jpeg::JpegEncoder, imageops::FilterType};
use std::{env, fs::File, io::BufWriter, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    // Нужны только размеры баннера и портрета. Исходные арты остаются в assets/.
    for (names, width) in [
        (["cover-2", "cover-3", "cover-4", "port"], 1024),
        (["human", "cat", "necrom", "devolar"], 128),
    ] {
        for name in names {
            let path = format!("assets/{name}.webp");
            println!("cargo:rerun-if-changed={path}");
            let source = image::open(path)?;
            let preview = if source.width() > width {
                source.resize(width, 2048, FilterType::Triangle)
            } else {
                source
            };
            let file = BufWriter::new(File::create(output.join(format!("{name}.jpg")))?);
            JpegEncoder::new_with_quality(file, 88).encode_image(&preview)?;
        }
    }
    Ok(())
}
