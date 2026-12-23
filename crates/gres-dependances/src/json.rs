//! Écriture de JSON minimale (la sortie de `etat`) : seules les chaînes
//! demandent du soin.

use core::fmt::Write as _;

/// Une chaîne JSON, guillemets compris : `"`, `\` et les caractères de
/// contrôle sont échappés.
#[must_use]
pub fn string(text: &str) -> String {
    let mut out = String::with_capacity(text.len().saturating_add(2));
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => {
                // Écrire dans une `String` ne peut pas échouer.
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Une chaîne JSON, ou `null`.
#[must_use]
pub fn optional(text: Option<&str>) -> String {
    text.map_or_else(|| "null".to_string(), string)
}
