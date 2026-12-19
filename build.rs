//! Bettet das Windows-Manifest und das Symbol in das Programm ein. Unter
//! macOS ist nichts zu tun, dort gehört das Symbol ins App-Bundle.

use std::path::PathBuf;

#[path = "src/icon.rs"]
mod icon;

/// Farbe des Symbols der EXE. Im Fenster zeigt die Farbe den Zustand.
const ICON_COLOR: [u8; 3] = [98, 84, 214];
const ICON_SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];

fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=src/icon.rs");
    // Maßgeblich ist das Zielsystem, nicht der Rechner, auf dem gebaut wird.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let dir = std::env::var("CARGO_MANIFEST_DIR").expect("von cargo gesetzt");
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{dir}\\app.manifest");

    let out = PathBuf::from(std::env::var("OUT_DIR").expect("von cargo gesetzt"));
    std::fs::write(out.join("app.ico"), ico()).expect("Symbol schreiben");
    let script = out.join("app.rc");
    std::fs::write(&script, "1 ICON \"app.ico\"\n").expect("Ressourcenskript schreiben");
    embed_resource::compile(&script, embed_resource::NONE)
        .manifest_required()
        .expect("Symbol einbetten");
}

/// ICO-Datei mit allen Größen als 32-Bit-Bitmaps.
fn ico() -> Vec<u8> {
    let images: Vec<_> = ICON_SIZES.iter().map(|&size| bitmap(size)).collect();
    let mut file = Vec::new();
    for value in [0, 1, ICON_SIZES.len() as u16] {
        file.extend(value.to_le_bytes());
    }
    let mut offset = 6 + 16 * images.len();
    for (size, image) in ICON_SIZES.iter().zip(&images) {
        // 256 wird als 0 geschrieben.
        let side = (size % 256) as u8;
        file.extend([side, side, 0, 0, 1, 0, 32, 0]);
        file.extend((image.len() as u32).to_le_bytes());
        file.extend((offset as u32).to_le_bytes());
        offset += image.len();
    }
    file.extend(images.concat());
    file
}

/// BITMAPINFOHEADER, BGRA-Pixel von unten nach oben und eine leere Maske.
fn bitmap(size: u32) -> Vec<u8> {
    let mut data = Vec::new();
    // Die Höhe zählt Bild und Maske. 1 Ebene, 32 Bit pro Pixel.
    for value in [40, size, size * 2, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
        data.extend(value.to_le_bytes());
    }
    let rgba = icon::render(size, ICON_COLOR);
    for row in rgba.chunks((size * 4) as usize).rev() {
        for pixel in row.chunks(4) {
            data.extend([pixel[2], pixel[1], pixel[0], pixel[3]]);
        }
    }
    // Maskenzeilen sind auf 4 Bytes aufgefüllt.
    data.resize(data.len() + (size.div_ceil(32) * 4 * size) as usize, 0);
    data
}
