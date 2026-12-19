//! Zeichnet das Programmsymbol: eine durchgeschnittene Note auf farbiger Kachel.
//!
//! `build.rs` bindet diese Datei ebenfalls ein und erzeugt daraus das Symbol der
//! EXE. Sie darf deshalb nur die Standardbibliothek verwenden.

/// Abtastpunkte pro Pixel und Richtung für glatte Kanten.
const SAMPLES: u32 = 4;
/// Punkt, durch den der Schnitt geht. Alle Maße sind Anteile der Kantenlänge.
const CUT_CENTER: (f32, f32) = (0.5, 0.5);
/// Richtung des Schnitts (Länge 1), von links unten nach rechts oben.
const CUT_DIRECTION: (f32, f32) = (0.966, -0.259);
const CUT_WIDTH: f32 = 0.085;
/// Versatz jeder Hälfte entlang des Schnitts.
const CUT_SHIFT: f32 = 0.04;

/// RGBA-Pixel (nicht vormultipliziert) eines quadratischen Symbols, zeilenweise
/// von oben.
pub fn render(size: u32, color: [u8; 3]) -> Vec<u8> {
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    let steps = (size * SAMPLES) as f32;
    for y in 0..size {
        for x in 0..size {
            let (mut tile, mut note) = (0u32, 0u32);
            for sample in 0..SAMPLES * SAMPLES {
                let u = ((x * SAMPLES + sample % SAMPLES) as f32 + 0.5) / steps;
                let v = ((y * SAMPLES + sample / SAMPLES) as f32 + 0.5) / steps;
                if in_tile(u, v) {
                    tile += 1;
                    note += u32::from(in_cut_note(u, v));
                }
            }
            // Nach unten etwas dunkler.
            let shade = 1.1 - 0.3 * (y as f32 + 0.5) / size as f32;
            let white = note as f32 / tile.max(1) as f32;
            for channel in color {
                let base = (f32::from(channel) * shade).min(255.0);
                rgba.push((base + (255.0 - base) * white).round() as u8);
            }
            rgba.push((tile * 255 / (SAMPLES * SAMPLES)) as u8);
        }
    }
    rgba
}

/// Kachel mit abgerundeten Ecken.
fn in_tile(u: f32, v: f32) -> bool {
    const HALF: f32 = 0.48;
    const RADIUS: f32 = 0.2;
    let dx = ((u - 0.5).abs() - (HALF - RADIUS)).max(0.0);
    let dy = ((v - 0.5).abs() - (HALF - RADIUS)).max(0.0);
    dx.hypot(dy) <= RADIUS
}

/// Die Note, deren Hälften am Schnitt auseinandergeschoben sind.
fn in_cut_note(u: f32, v: f32) -> bool {
    let (tx, ty) = CUT_DIRECTION;
    let (nx, ny) = (-ty, tx);
    let distance = (u - CUT_CENTER.0) * nx + (v - CUT_CENTER.1) * ny;
    if distance.abs() < CUT_WIDTH / 2.0 {
        return false;
    }
    let side = distance.signum();
    let (apart, along) = (side * CUT_WIDTH / 2.0, side * CUT_SHIFT);
    in_note(u - nx * apart + tx * along, v - ny * apart + ty * along)
}

/// Zwei Achtelnoten mit gemeinsamem Balken.
fn in_note(u: f32, v: f32) -> bool {
    const STEM: f32 = 0.075;
    const LEFT: f32 = 0.375;
    const RIGHT: f32 = 0.775;
    // Der Balken steigt nach rechts an.
    let top = 0.27 - 0.15 * (u - LEFT);
    let beam = (LEFT - STEM..=RIGHT).contains(&u) && (top..=top + 0.14).contains(&v);
    let note = |right: f32, head: f32| {
        let stem = (right - STEM..=right).contains(&u) && (top..=head).contains(&v);
        // Notenkopf: Ellipse, rechts leicht angehoben.
        let (dx, dy) = (u - (right - 0.095), v - head);
        let (a, b) = (dx * 0.94 - dy * 0.34, dx * 0.34 + dy * 0.94);
        stem || (a / 0.115).hypot(b / 0.085) <= 1.0
    };
    beam || note(LEFT, 0.72) || note(RIGHT, 0.66)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_are_transparent_and_note_is_cut() {
        const SIZE: u32 = 64;
        let rgba = render(SIZE, [200, 0, 0]);
        assert_eq!(rgba.len(), (SIZE * SIZE * 4) as usize);
        assert_eq!(rgba[3], 0);
        let center = ((SIZE / 2 * SIZE + SIZE / 2) * 4) as usize;
        assert_eq!(rgba[center + 1..center + 4], [0, 0, 255]);
        assert!(rgba.chunks(4).any(|pixel| pixel == [255; 4]));
        // Auf der Schnittlinie liegt nirgends ein Stück der Note.
        for step in -40..=40 {
            let t = step as f32 / 100.0;
            let u = CUT_CENTER.0 + t * CUT_DIRECTION.0;
            let v = CUT_CENTER.1 + t * CUT_DIRECTION.1;
            assert!(!in_cut_note(u, v));
        }
    }
}
